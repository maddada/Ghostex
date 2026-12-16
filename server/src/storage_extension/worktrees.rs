//! Every worktree Ghostex made (a session's `worktreeSession` marker names it), what may happen to
//! it, and removing one: merged ones with nothing uncommitted or unpushed, and unmerged ones idle
//! past `storageWorktreeIdleDays` after their unsaved work is kept on `refs/ghostex/kept/<name>`.
//!
//! CDXC:Storage 2026-12-16 DECISION:
//! User (Q3 "Also idle, work saved first", Q4 "One setting, moved to Storage"): Auto clean worktrees covers every worktree Ghostex made, and an unmerged one idle for `storageWorktreeIdleDays` goes after everything that never landed (uncommitted tracked files and untracked files git doesn't ignore, on top of its branch's commit) is saved as ONE commit on the hidden ref `refs/ghostex/kept/<worktree>`, through a temporary index (never the user's index or stash), with the branch kept. A save that fails keeps the worktree, listed with why. Never removed: a worktree a chat runs in or that waits on the user (every chat in it must be asleep and quiet, or closed), a coordinator's own worktree, the main checkout, anything Ghostex didn't make, or one holding files git ignores (`.env`) or hides, which no commit can keep. Merged worktrees still need nothing uncommitted or unpushed. Chats stay, asleep, and move to the project's folder when woken.
//! SEE-ALSO: server/src/server/work_cleanup_threads.rs (a coordinator's merged threads and their banner, same switch).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::domain::DomainRepository;
use crate::server::worktree_ops::{canonical_worktree_path_key, remove_session_worktree};
use crate::server::AppState;
use crate::session_git_status::{run_git_probe_command, run_git_probe_command_with_status};
use crate::storage::open_gxserver_database;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long a chat must have been quiet before its merged worktree goes (as the coordinator pass).
const QUIET_BEFORE_MERGED_MS: i64 = 20 * 60 * 1000;

/// What may happen to one worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    /// Merged, nothing uncommitted or unpushed: removed as it is.
    Merged,
    /// Idle past the limit: its unsaved work is kept on a hidden ref first.
    Idle,
    /// Listed, never removed now.
    Kept,
}

#[derive(Clone, Debug)]
pub(super) struct Worktree {
    pub(super) path: String,
    pub(super) project_id: String,
    /// Its folder's name, which names the kept ref.
    pub(super) name: String,
    pub(super) verdict: Verdict,
    /// One short line: "merged · nothing unpushed", "idle 45 days · 3 changes saved first".
    pub(super) detail: String,
    pub(super) last_used_ms: i64,
    /// A chat runs in it or waits on the user there.
    pub(super) busy: bool,
    pub(super) head: Option<String>,
}

/// What git says about a worktree.
#[derive(Default)]
struct GitFacts {
    readable: bool,
    head: Option<String>,
    changes: usize,
    hidden: Option<String>,
    merged: bool,
    unpushed: usize,
    has_remote: bool,
    last_write_ms: i64,
}

fn mtime_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

fn git_facts(path: &str) -> GitFacts {
    let mut facts = GitFacts::default();
    let Some(status) =
        run_git_probe_command(path, &["status", "--porcelain", "--untracked-files=all"])
    else {
        return facts;
    };
    let Some(head) = run_git_probe_command(path, &["rev-parse", "--verify", "HEAD"])
        .map(|head| head.trim().to_string())
        .filter(|head| !head.is_empty())
    else {
        return facts;
    };
    facts.readable = true;
    let changed: Vec<&str> = status
        .lines()
        .filter_map(|line| line.get(3..))
        .map(|file| file.trim().trim_matches('"'))
        .collect();
    facts.changes = changed.len();
    facts.hidden = match crate::worktree_sessions::worktree_hidden_work(path) {
        Some(Some(work)) => Some(work.describe()),
        Some(None) => None,
        None => Some("files git could not check".to_string()),
    };
    let default_ref = [
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
    ]
    .into_iter()
    .find(|candidate| {
        run_git_probe_command_with_status(path, &["rev-parse", "--verify", "--quiet", candidate])
            .is_some_and(|(code, _)| code == 0)
    });
    facts.has_remote = default_ref.is_some();
    facts.merged = default_ref.is_some_and(|base| {
        run_git_probe_command_with_status(path, &["merge-base", "--is-ancestor", &head, base])
            .is_some_and(|(code, _)| code == 0)
    });
    facts.unpushed =
        run_git_probe_command(path, &["rev-list", "--count", &head, "--not", "--remotes"])
            .and_then(|count| count.trim().parse().ok())
            .unwrap_or(0);
    // The last write: its commit, its index, and the files git lists as changed.
    let committed = run_git_probe_command(path, &["log", "-1", "--format=%ct", &head])
        .and_then(|seconds| seconds.trim().parse::<i64>().ok())
        .map(|seconds| seconds * 1000)
        .unwrap_or(0);
    let index = run_git_probe_command(path, &["rev-parse", "--git-path", "index"])
        .map(|index| {
            let index = Path::new(index.trim());
            if index.is_absolute() {
                mtime_ms(index)
            } else {
                mtime_ms(&Path::new(path).join(index))
            }
        })
        .unwrap_or(0);
    let files = changed
        .iter()
        .take(400)
        .map(|file| mtime_ms(&Path::new(path).join(file)))
        .max()
        .unwrap_or(0);
    facts.last_write_ms = committed.max(index).max(files);
    facts.head = Some(head);
    facts
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn iso_ms(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .map(|at| at.timestamp_millis())
        .unwrap_or(0)
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn is_inside(path: &str, worktree_key: &str) -> bool {
    Path::new(&canonical_worktree_path_key(path)).starts_with(Path::new(worktree_key))
}

/// The worktrees Ghostex made on this computer, each with what may happen to it. `idle_days` is
/// Auto clean worktrees' limit. Blocking (git and the database).
pub(super) fn list(state: &AppState, idle_days: u64) -> Vec<Worktree> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let projects: HashMap<String, String> = repository
        .list_projects()
        .unwrap_or_default()
        .iter()
        .filter_map(|project| {
            Some((
                project.get("projectId")?.as_str()?.to_string(),
                project.get("path")?.as_str()?.to_string(),
            ))
        })
        .collect();
    let project_keys: HashSet<String> = projects
        .values()
        .map(|path| canonical_worktree_path_key(path))
        .collect();
    let coordinators: HashSet<(String, String)> = crate::coordinators::list_coordinators(&db)
        .unwrap_or_default()
        .into_iter()
        .map(|record| record.key())
        .collect();
    let with_threads: HashSet<(String, String)> = crate::coordinators::list_threads(&db)
        .unwrap_or_default()
        .into_iter()
        .map(|thread| (thread.coordinator_project_id, thread.coordinator_session_id))
        .collect();
    let marked = repository
        .list_sessions_with_runtime_object(crate::worktree_sessions::WORKTREE_SESSION_RUNTIME_KEY)
        .unwrap_or_default();
    let all_sessions = repository.list_sessions(None).unwrap_or_default();
    let now_ms = chrono::Utc::now().timestamp_millis();

    // One entry per folder, with the project of the first chat that made it.
    let mut folders: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    for session in &marked {
        let Some(marker) = crate::worktree_sessions::read_worktree_session_marker(session) else {
            continue;
        };
        let key = canonical_worktree_path_key(&marker.path);
        if seen.insert(key) {
            folders.push((marker.path, text(session, "projectId")));
        }
    }

    let mut worktrees = Vec::new();
    for (path, project_id) in folders {
        let folder = Path::new(&path);
        // Only a linked worktree (its `.git` is a file), never a main checkout or a registered project.
        if !folder.is_dir() || !folder.join(".git").is_file() {
            continue;
        }
        let key = canonical_worktree_path_key(&path);
        if project_keys.contains(&key) {
            continue;
        }
        let Some(project_path) = projects.get(&project_id) else {
            continue;
        };
        if Path::new(&canonical_worktree_path_key(project_path)).starts_with(Path::new(&key)) {
            continue;
        }
        let name = folder
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();

        // The chats in it: busy unless closed, or asleep and quiet.
        let mut coordinator = false;
        let mut busy = false;
        let mut quiet_since = 0_i64;
        for session in all_sessions.iter().filter(|session| {
            crate::session_git_status::effective_session_git_cwd(session, None)
                .is_some_and(|cwd| is_inside(&cwd, &key))
                || crate::worktree_sessions::read_worktree_session_marker(session)
                    .is_some_and(|marker| canonical_worktree_path_key(&marker.path) == key)
        }) {
            let session_key = (text(session, "projectId"), text(session, "sessionId"));
            if coordinators.contains(&session_key) || with_threads.contains(&session_key) {
                coordinator = true;
            }
            quiet_since = quiet_since.max(iso_ms(&crate::presentation::last_active_at(session)));
            match text(session, "lifecycleState").as_str() {
                "stopped" => {}
                "sleeping" => {
                    let idle = crate::presentation::build_presentation_session_delta(
                        &db,
                        &repository,
                        &session_key.0,
                        &session_key.1,
                    )
                    .ok()
                    .and_then(|delta| delta.get("session").cloned())
                    .is_some_and(|presentation| crate::server::is_idle_thread(&presentation));
                    busy |= !idle;
                }
                _ => busy = true,
            }
        }

        let facts = git_facts(&path);
        let last_used_ms = quiet_since.max(facts.last_write_ms);
        let idle_ms = now_ms.saturating_sub(last_used_ms);
        let idle_for = idle_ms / DAY_MS;
        let mut worktree = Worktree {
            path: path.clone(),
            project_id: project_id.clone(),
            name,
            verdict: Verdict::Kept,
            detail: String::new(),
            last_used_ms,
            busy,
            head: facts.head.clone(),
        };
        worktree.detail = if coordinator {
            "a coordinator works in it".to_string()
        } else if busy {
            "a chat is using it".to_string()
        } else if !facts.readable {
            "git could not read it".to_string()
        } else if facts.merged && facts.changes == 0 && facts.hidden.is_none() {
            if now_ms.saturating_sub(quiet_since) < QUIET_BEFORE_MERGED_MS {
                "merged · its chat was just used".to_string()
            } else {
                worktree.verdict = Verdict::Merged;
                "merged · nothing unpushed".to_string()
            }
        } else if let Some(hidden) = &facts.hidden {
            format!("{hidden} that can't be saved")
        } else {
            let mut unsaved = Vec::new();
            if facts.changes > 0 {
                unsaved.push(format!(
                    "{} not committed",
                    plural(facts.changes, "change", "changes")
                ));
            }
            if facts.unpushed > 0 {
                unsaved.push(format!(
                    "{} not pushed",
                    plural(facts.unpushed, "commit", "commits")
                ));
            }
            if unsaved.is_empty() {
                unsaved.push(if facts.has_remote {
                    "not merged".to_string()
                } else {
                    "no remote to check against".to_string()
                });
            }
            let unsaved = unsaved.join(", ");
            if idle_ms >= (idle_days as i64).saturating_mul(DAY_MS) {
                worktree.verdict = Verdict::Idle;
                format!(
                    "idle {} · {unsaved}, kept on a hidden branch first",
                    plural(idle_for.max(0) as usize, "day", "days")
                )
            } else {
                unsaved
            }
        };
        worktrees.push(worktree);
    }
    worktrees
}

/// A ref name made from the worktree's folder name.
fn kept_ref(name: &str) -> String {
    let mut clean: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect();
    while clean.contains("..") {
        clean = clean.replace("..", ".");
    }
    let clean = clean.trim_matches(|character| character == '.' || character == '-');
    let clean = clean.strip_suffix(".lock").unwrap_or(clean);
    format!(
        "refs/ghostex/kept/{}",
        if clean.is_empty() { "worktree" } else { clean }
    )
}

/// Runs git in `path` with `GIT_INDEX_FILE` and extra variables; its trimmed stdout on success.
fn git_with(
    path: &str,
    index: &Path,
    env: &[(&str, &str)],
    args: &[&str],
) -> Result<String, String> {
    let mut command = std::process::Command::new("git");
    command
        .current_dir(path)
        .args(args)
        .env("GIT_INDEX_FILE", index)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null());
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command
        .output()
        .map_err(|error| format!("git could not run: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The tree of everything in the worktree that git doesn't ignore, through a temporary index.
fn snapshot_tree(path: &str, index: &Path) -> Result<String, String> {
    let _ = std::fs::remove_file(index);
    git_with(path, index, &[], &["read-tree", "HEAD"])?;
    git_with(path, index, &[], &["add", "-A", "--", "."])?;
    git_with(path, index, &[], &["write-tree"])
}

/// Saves everything in the worktree that never landed as one commit on top of its HEAD, on
/// `refs/ghostex/kept/<name>`, and answers the ref and the saved tree. The user's index, stash and
/// branches are never touched.
fn save_kept(path: &str, name: &str, head: &str) -> Result<(String, String), String> {
    let index = std::env::temp_dir().join(format!(
        "ghostex-kept-index-{}-{}",
        std::process::id(),
        crate::components::unique()
    ));
    let result = (|| {
        let tree = snapshot_tree(path, &index)?;
        let head_tree = git_with(
            path,
            &index,
            &[],
            &["rev-parse", &format!("{head}^{{tree}}")],
        )?;
        let commit = if tree == head_tree {
            head.to_string()
        } else {
            // An author for the commit when git has none configured here.
            let configured = git_with(path, &index, &[], &["config", "user.email"]).is_ok();
            let identity: &[(&str, &str)] = if configured {
                &[]
            } else {
                &[
                    ("GIT_AUTHOR_NAME", "Ghostex"),
                    ("GIT_AUTHOR_EMAIL", "ghostex@localhost"),
                    ("GIT_COMMITTER_NAME", "Ghostex"),
                    ("GIT_COMMITTER_EMAIL", "ghostex@localhost"),
                ]
            };
            git_with(
                path,
                &index,
                identity,
                &[
                    "commit-tree",
                    &tree,
                    "-p",
                    head,
                    "-m",
                    &format!(
                        "Ghostex kept the unsaved work of {name} before removing its idle worktree"
                    ),
                ],
            )?
        };
        let reference = kept_ref(name);
        git_with(path, &index, &[], &["update-ref", &reference, &commit])?;
        Ok((reference, tree))
    })();
    let _ = std::fs::remove_file(&index);
    result
}

/// What removing one worktree did.
pub(super) struct Removed {
    pub(super) kept_ref: Option<String>,
}

/// Removes one worktree the list allows to go now, checking it again first. Idle ones are kept on
/// their hidden ref before the folder goes; the branch always stays.
pub(super) async fn remove(
    state: &Arc<AppState>,
    path: &str,
    idle_days: u64,
) -> Result<Removed, String> {
    let wanted = canonical_worktree_path_key(path);
    let check_state = state.clone();
    let current = tokio::task::spawn_blocking(move || {
        list(&check_state, idle_days)
            .into_iter()
            .find(|worktree| canonical_worktree_path_key(&worktree.path) == wanted)
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(|| "it is not a worktree Ghostex made".to_string())?;
    let head = current
        .head
        .clone()
        .ok_or_else(|| "git could not read it".to_string())?;
    let mut kept = None;
    match current.verdict {
        Verdict::Kept => return Err(current.detail),
        Verdict::Merged => {}
        Verdict::Idle => {
            let (save_path, save_name, save_head) =
                (current.path.clone(), current.name.clone(), head.clone());
            let (reference, tree) =
                tokio::task::spawn_blocking(move || save_kept(&save_path, &save_name, &save_head))
                    .await
                    .map_err(|_| "saving its work stopped".to_string())?
                    .map_err(|error| {
                        format!("its work could not be saved ({error}), so it was kept")
                    })?;
            // Nothing written since the save: the same tree again, on the same commit.
            let (check_path, check_head) = (current.path.clone(), head.clone());
            let unchanged = tokio::task::spawn_blocking(move || {
                let index = std::env::temp_dir().join(format!(
                    "ghostex-kept-check-{}-{}",
                    std::process::id(),
                    crate::components::unique()
                ));
                let again = snapshot_tree(&check_path, &index);
                let _ = std::fs::remove_file(&index);
                let head_now =
                    run_git_probe_command(&check_path, &["rev-parse", "--verify", "HEAD"])
                        .map(|head| head.trim().to_string());
                again.ok() == Some(tree) && head_now.as_deref() == Some(check_head.as_str())
            })
            .await
            .unwrap_or(false);
            if !unchanged {
                return Err("it changed while its work was being saved, so it was kept".to_string());
            }
            kept = Some(reference);
        }
    }
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(current.project_id));
    params.insert("worktreePath".to_string(), json!(current.path));
    params.insert("keepBranch".to_string(), json!(true));
    if current.verdict == Verdict::Idle {
        // Its work is on the kept ref; ignored and hidden files were refused above.
        params.insert("force".to_string(), json!(true));
    }
    match remove_session_worktree(state, &params).await {
        Ok(result) if result.get("removed").and_then(Value::as_bool) == Some(true) => {
            Ok(Removed { kept_ref: kept })
        }
        Ok(result) => Err(result
            .get("warnings")
            .and_then(Value::as_array)
            .and_then(|warnings| warnings.first())
            .and_then(Value::as_str)
            .unwrap_or("git kept the worktree")
            .to_string()),
        Err(error) => Err(match error {
            crate::server::worktree_ops::ProjectWorktreeOperationError::Domain(error) => {
                error.message
            }
            crate::server::worktree_ops::ProjectWorktreeOperationError::Typed(error) => {
                error.message
            }
            crate::server::worktree_ops::ProjectWorktreeOperationError::ProjectPath(_) => {
                "its folder could not be read".to_string()
            }
        }),
    }
}
