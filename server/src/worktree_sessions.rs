/*
CDXC:Worktrees 2026-07-29-00:00:
Sidebar V2 treats a worktree as an ATTRIBUTE of a session (its cwd plus the
branch checked out there), never as a registered sibling project. This module
owns the parts of that model that are pure or process-local:

- the temp-branch vocabulary (`ghostex/<8 lowercase hex>`) and the worktree
  directory naming that pairs with it,
- the marker gxserver stamps on a session it created inside a worktree, which is
  the ONLY authority the later branch auto-rename trusts,
- the small, time-boxed git plumbing those two need.

The endpoint orchestration (`/api/createWorktreeSession`,
`/api/removeSessionWorktree`) lives in `server.rs` next to the other worktree
endpoints, because it composes registered-project scope resolution, the typed
operation command builders, and the ordinary session-creation machinery.
*/

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use ghostex_paths::git_safety::AskedBy;
use rand::RngExt;
use serde_json::{json, Map, Value};

use crate::session_git_status::{resolve_default_branch, DefaultBranch};

/// Every branch gxserver creates for a worktree session starts here.
pub const WORKTREE_TEMP_BRANCH_PREFIX: &str = "ghostex/";
/// `ghostex/<8 lowercase hex>` — the temporary name a worktree session starts on.
pub const WORKTREE_TEMP_BRANCH_SUFFIX_LENGTH: usize = 8;
/// Runtime-settings key holding the marker described at the top of this file.
pub const WORKTREE_SESSION_RUNTIME_KEY: &str = "worktreeSession";
/// Marker flag for a session started on a branch the caller named (a work-mode ticket branch):
/// the auto-rename never touches it.
pub const WORKTREE_SESSION_CHOSEN_BRANCH_KEY: &str = "branchChosen";
/// Cadence of the temp-branch auto-rename pass.
pub const WORKTREE_BRANCH_RENAME_SWEEP_INTERVAL_SECONDS: u64 = 60;
/// At most this many branches are renamed per pass, so a machine that somehow
/// accumulated many pending renames still spends bounded time per minute.
pub const WORKTREE_BRANCH_RENAME_MAX_PER_PASS: usize = 8;

const RENAMED_BRANCH_SLUG_MAX_CHARS: usize = 48;
const BRANCH_COLLISION_ATTEMPTS: usize = 20;
const COMMAND_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Local git plumbing (rev-parse, symbolic-ref, branch -m) is fast on a healthy
/// repository; anything slower is a wedged repository, not work worth waiting on.
pub const WORKTREE_GIT_COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
/// `git fetch origin` talks to a network remote, so it gets a real budget.
pub const WORKTREE_FETCH_COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------------------
// temp-branch vocabulary
// ---------------------------------------------------------------------------

/// A fresh 8-character lowercase hex suffix. Randomness is what makes a retry
/// after a failed create collide with neither a leftover branch nor a leftover
/// directory; cleanup still runs, this is the belt to that suspenders.
pub fn create_temp_branch_suffix() -> String {
    let mut rng = rand::rng();
    (0..WORKTREE_TEMP_BRANCH_SUFFIX_LENGTH)
        .map(|_| {
            let digit: u8 = rng.random_range(0..16);
            char::from_digit(u32::from(digit), 16).unwrap_or('0')
        })
        .collect()
}

pub fn temp_branch_name(suffix: &str) -> String {
    format!("{WORKTREE_TEMP_BRANCH_PREFIX}{suffix}")
}

/// True only for the exact `ghostex/<8 lowercase hex>` shape this module mints.
/// A branch a human named `ghostex/my-fix` is deliberately NOT a temp branch:
/// auto-rename and rollback branch deletion both key off this.
pub fn is_worktree_temp_branch(branch: &str) -> bool {
    let Some(suffix) = branch.strip_prefix(WORKTREE_TEMP_BRANCH_PREFIX) else {
        return false;
    };
    suffix.len() == WORKTREE_TEMP_BRANCH_SUFFIX_LENGTH
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A branch gxserver is allowed to delete as part of worktree cleanup: either a
/// still-unnamed temp branch or the `ghostex/<slug>` it was renamed to.
pub fn is_managed_worktree_branch(branch: &str) -> bool {
    if is_worktree_temp_branch(branch) {
        return true;
    }
    let Some(slug) = branch.strip_prefix(WORKTREE_TEMP_BRANCH_PREFIX) else {
        return false;
    };
    !slug.is_empty()
        && slug != "automation"
        && !slug.starts_with("automation/")
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// The folder a new worktree of the project at `source_path` is made in: beside the project,
/// unless Settings > Projects > For every project > New worktrees go in (`globalWorktreesFolder`)
/// is set, then that project's own subfolder there (`<folder>/<project folder name>`).
///
/// CDXC:Worktrees 2026-12-14 WHY: one computer's home disk filled to 100% with ~150 thread
/// worktrees and their build output beside the project; the user asked for every new thread's
/// worktree to land on a second disk instead. A folder that cannot be made on this computer (a
/// path from another computer, a disk that is not mounted) falls back to beside the project, so
/// a worktree is never refused for it.
pub fn worktree_parent_directory(source_path: &Path) -> std::path::PathBuf {
    let configured =
        crate::global_project_defaults::read_global_project_defaults().worktrees_folder;
    let planned = planned_worktree_parent_directory(source_path, &configured);
    if planned.as_path() != sibling_worktree_parent(source_path)
        && std::fs::create_dir_all(&planned).is_err()
    {
        return sibling_worktree_parent(source_path).to_path_buf();
    }
    planned
}

/// [`worktree_parent_directory`] without the settings read or the folder creation.
pub fn planned_worktree_parent_directory(
    source_path: &Path,
    configured_folder: &str,
) -> std::path::PathBuf {
    match configured_worktrees_folder(configured_folder) {
        Some(folder) => {
            let project = source_path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or("project");
            folder.join(project)
        }
        None => sibling_worktree_parent(source_path).to_path_buf(),
    }
}

/// The configured Worktrees folder as an absolute path (`~/` expanded), or `None` when it is
/// unset or not absolute.
pub fn configured_worktrees_folder(configured_folder: &str) -> Option<std::path::PathBuf> {
    let configured = configured_folder.trim();
    if configured.is_empty() {
        return None;
    }
    let path = crate::agent_hooks::probing::expand_home_path(configured);
    // Lexically, like the typed guard's paths (`..` collapsed, symlinks kept), so both compare alike.
    path.is_absolute().then(|| {
        std::path::PathBuf::from(crate::typed_operations::values::normalize_path_string(path))
    })
}

/// The configured Worktrees folder read from settings; see [`configured_worktrees_folder`].
fn current_worktrees_folder() -> Option<std::path::PathBuf> {
    configured_worktrees_folder(
        &crate::global_project_defaults::read_global_project_defaults().worktrees_folder,
    )
}

/// Whether `candidate` is inside the configured Worktrees folder (component-wise).
pub fn is_in_worktrees_folder(candidate: &Path) -> bool {
    current_worktrees_folder().is_some_and(|folder| candidate.starts_with(folder))
}

/// Whether `candidate` is a worktree git already lists for the repository at `source_path`, or
/// sits in the same folder as one (where Rename puts it).
///
/// CDXC:Worktrees 2026-12-14 WHY: the Worktrees folder only decides where new worktrees go; one
/// made there stays usable (remove, rename) after the setting is cleared or changed.
pub fn is_existing_worktree_place_of(source_path: &Path, candidate: &Path) -> bool {
    // Bounded (a stalled git must not hold the request) and on the live PATH, as typed git
    // commands are.
    let mut command = crate::platform::git_program::git_command(
        source_path,
        &["worktree", "list", "--porcelain"],
    );
    command.stdin(Stdio::null()).stderr(Stdio::null());
    if let Some(path) = crate::typed_operations::values::typed_operation_path() {
        command.env("PATH", path);
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(command.output());
    });
    let Ok(Ok(output)) = receiver.recv_timeout(Duration::from_secs(3)) else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    // Symlinked spellings of one folder count as the same place.
    let resolve = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let candidate_resolved = resolve(candidate);
    let candidate_parent = candidate.parent().map(resolve);
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(|path| resolve(Path::new(path)))
        .any(|path| {
            path == candidate_resolved
                || (candidate_parent.is_some() && path.parent() == candidate_parent.as_deref())
        })
}

fn sibling_worktree_parent(source_path: &Path) -> &Path {
    source_path.parent().unwrap_or_else(|| Path::new("/"))
}

/// Worktree folders are named `<project>-<name>`, matching the existing
/// `createProjectWorktree` convention; they sit in [`worktree_parent_directory`], which the typed
/// operation path guard ("inside the worktree family directory") accepts.
pub fn worktree_directory_name(project_folder_name: &str, suffix: &str) -> String {
    let folder = project_folder_name.trim();
    if folder.is_empty() {
        format!("worktree-{suffix}")
    } else {
        format!("{folder}-{suffix}")
    }
}

/*
CDXC:Worktrees 2026-08-09-18:40:
Renaming a worktree types ONE name that becomes two things: the branch keeps it
verbatim (so `feat/kanban-assignee` is possible) while the folder gets this slug,
because `/` cannot be part of a directory name. This mirrors
`worktreeRenameFolderSlug` in `packages/shared/worktree-rename-name.ts` (deleted 2026-10-01) — the daemon slugs
the name itself rather than accepting a destination path from a renderer, so a
client can never point the move at a directory the user did not name. Case is
preserved on purpose: `slugify_branch_title` above lowercases because it slugs a
sentence, and lowercasing a name the user typed would rename their folder to
something they did not ask for.
*/
pub fn worktree_rename_folder_slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.trim().chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
            slug.push(character);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.len() <= RENAMED_BRANCH_SLUG_MAX_CHARS {
        return slug;
    }
    let cut = &slug[..RENAMED_BRANCH_SLUG_MAX_CHARS];
    let truncated = match cut.rfind('-') {
        Some(boundary) if boundary > 0 => &cut[..boundary],
        _ => cut,
    };
    truncated.trim_end_matches('-').to_string()
}

/// `origin/main`, `refs/remotes/origin/main` and `main` all name the same branch
/// on the remote; `startFromOrigin` needs the bare name to look it up.
pub fn base_branch_short_name(base_ref: &str) -> String {
    let trimmed = base_ref.trim();
    trimmed
        .strip_prefix("refs/remotes/origin/")
        .or_else(|| trimmed.strip_prefix("refs/heads/"))
        .or_else(|| trimmed.strip_prefix("origin/"))
        .unwrap_or(trimmed)
        .to_string()
}

// ---------------------------------------------------------------------------
// title slugs
// ---------------------------------------------------------------------------

/// `"Fix the flaky login test"` → `"fix-the-flaky-login-test"`. Restricted to
/// `[a-z0-9-]` so the result is always a legal ref component; `None` when a
/// title carries no usable characters at all (emoji-only, CJK-only, …).
pub fn slugify_branch_title(title: &str) -> Option<String> {
    let mut slug = String::new();
    for character in title.trim().chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        return None;
    }
    let truncated = if slug.len() <= RENAMED_BRANCH_SLUG_MAX_CHARS {
        slug
    } else {
        let cut = &slug[..RENAMED_BRANCH_SLUG_MAX_CHARS];
        match cut.rfind('-') {
            Some(boundary) if boundary > 0 => cut[..boundary].to_string(),
            _ => cut.to_string(),
        }
    };
    let truncated = truncated.trim_matches('-').to_string();
    (!truncated.is_empty()).then_some(truncated)
}

/// The `ghostex/<slug>` name to rename onto, with a numeric suffix when the
/// obvious name is taken. `None` when the title yields no slug, or when every
/// candidate collides.
pub fn resolve_renamed_branch_name(
    title: &str,
    current_branch: &str,
    branch_exists: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let slug = slugify_branch_title(title)?;
    for index in 0..BRANCH_COLLISION_ATTEMPTS {
        let candidate = if index == 0 {
            format!("{WORKTREE_TEMP_BRANCH_PREFIX}{slug}")
        } else {
            format!("{WORKTREE_TEMP_BRANCH_PREFIX}{slug}-{}", index + 1)
        };
        if candidate == current_branch {
            return None;
        }
        if !branch_exists(&candidate) {
            return Some(candidate);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// session marker
// ---------------------------------------------------------------------------

/// What gxserver remembers about a session it started inside a worktree it made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeSessionMarker {
    pub branch: String,
    pub initial_title: String,
    pub path: String,
    pub renamed_at: Option<String>,
}

pub fn worktree_session_marker_value(
    branch: &str,
    path: &str,
    initial_title: &str,
    created_at: &str,
) -> Value {
    json!({
        "branch": branch,
        "createdAt": created_at,
        "initialTitle": initial_title,
        "path": path,
    })
}

pub fn read_worktree_session_marker(session: &Value) -> Option<WorktreeSessionMarker> {
    let marker = session
        .get("runtimeSettings")
        .and_then(Value::as_object)?
        .get(WORKTREE_SESSION_RUNTIME_KEY)
        .and_then(Value::as_object)?;
    let text = |key: &str| {
        marker
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Some(WorktreeSessionMarker {
        branch: text("branch")?,
        initial_title: text("initialTitle").unwrap_or_default(),
        path: text("path")?,
        renamed_at: text("renamedAt"),
    })
}

/// The rename this session is due, or `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeBranchRenamePlan {
    pub from_branch: String,
    pub project_id: String,
    pub session_id: String,
    pub title: String,
    pub worktree_path: String,
}

/*
Auto-rename gate. All of these must hold, and they are deliberately strict:
renaming a branch is a mutation on the user's repository, so gxserver only ever
touches a branch it minted itself, on a session it created, that still carries
its original placeholder title source, and only once.

- the session carries this module's marker (so the branch is ours),
- the recorded branch is still the `ghostex/<8hex>` temp shape (a branch already
  renamed, or one the user renamed by hand, is finished business),
- the session has a REAL title: different from the one gxserver created it with,
  and no longer the placeholder title source every fresh row starts on,
- the session was not started on a branch the caller chose (a work-mode ticket
  branch carries `branchChosen`; it already has its final name).
*/
pub fn plan_worktree_branch_rename(session: &Value) -> Option<WorktreeBranchRenamePlan> {
    let chosen_branch = session
        .pointer(&format!(
            "/runtimeSettings/{WORKTREE_SESSION_RUNTIME_KEY}/{WORKTREE_SESSION_CHOSEN_BRANCH_KEY}"
        ))
        .and_then(Value::as_bool)
        == Some(true);
    if chosen_branch {
        return None;
    }
    let marker = read_worktree_session_marker(session)?;
    if marker.renamed_at.is_some() || !is_worktree_temp_branch(&marker.branch) {
        return None;
    }
    let title = session
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())?;
    if title == marker.initial_title {
        return None;
    }
    let title_source = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("titleSource"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("placeholder");
    if title_source.is_empty() || title_source == "placeholder" {
        return None;
    }
    Some(WorktreeBranchRenamePlan {
        from_branch: marker.branch,
        project_id: session
            .get("projectId")
            .and_then(Value::as_str)?
            .to_string(),
        session_id: session
            .get("sessionId")
            .and_then(Value::as_str)?
            .to_string(),
        title: title.to_string(),
        worktree_path: marker.path,
    })
}

/// The session's runtime settings with `mutate` applied to its V2 worktree
/// marker, ready to hand to `update_session`. `None` when the session carries no
/// marker, which is the signal that it is not a worktree session at all — the
/// one shape both marker rewrites below share.
fn runtime_settings_with_mutated_worktree_marker(
    session: &Value,
    mutate: impl FnOnce(&mut Map<String, Value>),
) -> Option<Map<String, Value>> {
    let mut runtime_settings = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut marker = runtime_settings
        .get(WORKTREE_SESSION_RUNTIME_KEY)
        .and_then(Value::as_object)
        .cloned()?;
    mutate(&mut marker);
    runtime_settings.insert(
        WORKTREE_SESSION_RUNTIME_KEY.to_string(),
        Value::Object(marker),
    );
    Some(runtime_settings)
}

/// The session's runtime settings with the marker's branch replaced and the
/// rename stamped, ready to hand to `update_session`.
pub fn runtime_settings_with_renamed_worktree_branch(
    session: &Value,
    branch: &str,
    renamed_at: &str,
) -> Option<Map<String, Value>> {
    runtime_settings_with_mutated_worktree_marker(session, |marker| {
        marker.insert("branch".to_string(), json!(branch));
        marker.insert("renamedAt".to_string(), json!(renamed_at));
    })
}

/*
CDXC:Worktrees 2026-08-09-18:40:
A moved worktree leaves the marker's `path` pointing at a folder that no longer
exists, and `run_worktree_git` no-ops on a non-directory cwd — so a stale marker
silently disables that session's auto-rename forever, and `remove_session_worktree`
rejects the published path and strands the checkout. Rewrite `path` (and `branch`
in the same pass when the rename covered the branch too, so the caller writes one
`update_session` per session instead of two) and leave every other marker field
alone: `initialTitle`, `createdAt`, and `renamedAt` still mean what they meant.
*/
pub fn runtime_settings_with_moved_worktree_path(
    session: &Value,
    path: &str,
    branch: Option<&str>,
) -> Option<Map<String, Value>> {
    runtime_settings_with_mutated_worktree_marker(session, |marker| {
        marker.insert("path".to_string(), json!(path));
        if let Some(branch) = branch {
            marker.insert("branch".to_string(), json!(branch));
        }
    })
}

// ---------------------------------------------------------------------------
// what removing a worktree would lose
// ---------------------------------------------------------------------------

/// Folders a build or an install makes again, which removing a worktree may delete.
const REBUILDABLE_FOLDERS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "__pycache__",
    ".turbo",
    ".pytest_cache",
    "coverage",
    ".cache",
];

/// Ignored files that hold nothing of the user's: Finder's folder settings and TypeScript's build
/// info. Never `.env` or a database, which only count as rebuildable inside a build folder.
const HARMLESS_FILES: &[&str] = &[".DS_Store"];
const HARMLESS_SUFFIXES: &[&str] = &[".tsbuildinfo"];

/// An ignored path removing the worktree may delete: inside a rebuildable folder, or a harmless file.
fn is_rebuildable(path: &str) -> bool {
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    let name = parts.last().copied().unwrap_or_default();
    parts.iter().any(|part| REBUILDABLE_FOLDERS.contains(part))
        || HARMLESS_FILES.contains(&name)
        || HARMLESS_SUFFIXES
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

/// What `git worktree remove` would delete without `--force` though `git status --porcelain`
/// shows nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeHiddenWork {
    /// Files git ignores outside the rebuildable folders (`.env`, a local database), first few.
    Ignored(Vec<String>),
    /// Tracked files marked skip-worktree or assume-unchanged, whose edits git status hides.
    Hidden(Vec<String>),
}

impl WorktreeHiddenWork {
    /// A short code clients map to their own words (`autoKept`).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Ignored(_) => "ignored",
            Self::Hidden(_) => "hidden",
        }
    }

    /// One line for a warning or a log, naming the first files.
    pub fn describe(&self) -> String {
        let (what, paths) = match self {
            Self::Ignored(paths) => ("files git ignores", paths),
            Self::Hidden(paths) => ("changes git status hides", paths),
        };
        format!("{what} ({})", paths.join(", "))
    }
}

/// CDXC:WorkMode 2026-11-20 WHY: `git worktree remove` without `--force` refuses only what
/// `git status` shows, so a clean status still deleted an ignored `.env` or local database and
/// edits hidden by skip-worktree (reproduced in the Opus review of the merged-thread cleanup). Clean
/// up, Clean up all and the pass that cleans up by itself keep such a worktree and say why; a build
/// folder that can be made again does not count. `None` from git means the check could not run, which
/// callers treat as "keep it".
pub fn worktree_hidden_work(worktree_path: &str) -> Option<Option<WorktreeHiddenWork>> {
    let status = crate::session_git_status::run_git_probe_command(
        worktree_path,
        &[
            "status",
            "--porcelain",
            "--ignored=matching",
            "--untracked-files=all",
        ],
    )?;
    let ignored: Vec<String> = status
        .lines()
        .filter_map(|line| line.strip_prefix("!! "))
        .map(|path| path.trim().trim_matches('"').to_string())
        .filter(|path| !is_rebuildable(path))
        .collect();
    if !ignored.is_empty() {
        return Some(Some(WorktreeHiddenWork::Ignored(first_paths(ignored))));
    }
    let listed =
        crate::session_git_status::run_git_probe_command(worktree_path, &["ls-files", "-v"])?;
    let hidden: Vec<String> = listed
        .lines()
        .filter_map(|line| {
            let flag = line.chars().next()?;
            (flag == 'S' || flag.is_ascii_lowercase())
                .then(|| line.get(2..).unwrap_or_default().trim().to_string())
        })
        .collect();
    if !hidden.is_empty() {
        return Some(Some(WorktreeHiddenWork::Hidden(first_paths(hidden))));
    }
    Some(None)
}

fn first_paths(mut paths: Vec<String>) -> Vec<String> {
    let more = paths.len().saturating_sub(3);
    paths.truncate(3);
    if more > 0 {
        paths.push(format!("{more} more"));
    }
    paths
}

// ---------------------------------------------------------------------------
// removed worktree
// ---------------------------------------------------------------------------

/// Runtime-settings key that replaces `worktreeSession` once the session's
/// worktree folder is gone and the session moved to its project's folder: the
/// old marker plus `removedAt`. Its presence also tells the Codex resume to pass
/// the new folder (`with_codex_moved_cwd` in agents/resume_plan.rs).
pub const REMOVED_WORKTREE_SESSION_RUNTIME_KEY: &str = "removedWorktreeSession";

/// CDXC:Worktrees 2026-10-15 WHY:
/// Merged worktrees are deleted on purpose (an orchestrator removes a thread's worktree once its branch is merged), but the session record kept the deleted folder as its cwd, so opening the finished thread, waking it to send a message, or `orchestrator reopen` all hit "Session restore is blocked because its working directory is unavailable". A session gxserver started inside a worktree it made, whose folder is gone while its project's folder still exists, moves to the project's folder for good: the cwd is rewritten and the marker becomes `removedWorktreeSession`, so the branch it no longer sits on stops showing. Any other missing folder stays blocked. Claude resumes a conversation by id from any folder and keeps writing the transcript it already has (verified with Claude Code 2.1.296), so `agentSessionPath` stays valid; Codex resumes into the folder its rollout recorded, even a deleted one, and needs `-C` (see the resume plan).
/// SEE-ALSO: `remove_session_worktree` (server/worktree_ops/sessions.rs) moves the sessions as it removes the folder; `create_attach_session_metadata` and `start_session_provider` (zmx/provider.rs) move any session whose worktree was removed some other way.
pub fn plan_removed_worktree_move(
    session: &Value,
    project: &Value,
    removed_at: &str,
) -> Option<(String, Map<String, Value>)> {
    let cwd = session
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())?;
    if Path::new(cwd).exists() {
        return None;
    }
    // On a drive that isn't connected it was not removed: the session waits for the drive.
    if ghostex_paths::missing_folder::diagnose_missing_folder(cwd).is_some_and(|diagnosis| {
        diagnosis.cause == ghostex_paths::missing_folder::MissingFolderCause::Drive
    }) {
        return None;
    }
    // A coordinator's thread cleaned up for its merged PR stays where it was: in the project's
    // folder it would run on the user's own checkout (crate::work_mode::cleaned_thread_wake_refusal).
    if crate::work_mode::cleaned_thread_holds_place(session) {
        return None;
    }
    let marker = read_worktree_session_marker(session)?;
    let worktree_path = Path::new(marker.path.trim_end_matches('/'));
    if !Path::new(cwd).starts_with(worktree_path) {
        return None;
    }
    let project_path = project
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())?;
    if !Path::new(project_path).is_dir() || Path::new(project_path).starts_with(worktree_path) {
        return None;
    }
    let mut runtime_settings = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()?;
    let mut record = runtime_settings
        .remove(WORKTREE_SESSION_RUNTIME_KEY)?
        .as_object()
        .cloned()?;
    record.insert("removedAt".to_string(), json!(removed_at));
    runtime_settings.insert(
        REMOVED_WORKTREE_SESSION_RUNTIME_KEY.to_string(),
        Value::Object(record),
    );
    Some((project_path.to_string(), runtime_settings))
}

/// Moves `session` to its project's folder when `plan_removed_worktree_move`
/// says its worktree is gone, and returns the stored result; `None` leaves the
/// session as it was.
pub fn move_session_out_of_removed_worktree(
    repository: &crate::domain::DomainRepository<'_>,
    project: &Value,
    session: &Value,
) -> Result<Option<Value>, crate::domain::DomainStateError> {
    let removed_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let Some((cwd, runtime_settings)) = plan_removed_worktree_move(session, project, &removed_at)
    else {
        return Ok(None);
    };
    let mut update = Map::new();
    for key in ["projectId", "sessionId"] {
        update.insert(
            key.to_string(),
            session.get(key).cloned().unwrap_or(Value::Null),
        );
    }
    update.insert("cwd".to_string(), json!(cwd));
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    repository.update_session(&update).map(Some)
}

// ---------------------------------------------------------------------------
// git plumbing
// ---------------------------------------------------------------------------

/*
A time-boxed `git` capture, shaped like the session-git-status probe's: stdout is
drained by a helper thread for the child's whole lifetime (a poll-then-read loop
deadlocks against a child blocked on a full pipe), optional locks are disabled so
gxserver never contends with the user's own git, and terminal prompts are off so
a credential prompt cannot wedge the daemon. A timeout kills the child and
everything it started (`ProcessTree`), which also closes the pipe the reader is
joined on, and reads as an ordinary failure.
*/
pub fn run_worktree_git(cwd: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let (succeeded, reader) = run_worktree_git_process(cwd, args, timeout, true)?;
    if !succeeded {
        return None;
    }
    let output = crate::platform::process::join_reader_within(
        reader?,
        Instant::now() + crate::platform::process::COMMAND_READER_GRACE,
        "git",
    )?;
    Some(String::from_utf8_lossy(&output).trim().to_string())
}

/// Whether `git` exited 0 within `timeout`, for a command whose output nobody reads (a fetch, a
/// rename). Its stdout goes nowhere, so a process git left behind holding it open cannot turn a
/// success into a failure the way a missed reader grace does in `run_worktree_git`.
pub fn worktree_git_succeeds(cwd: &str, args: &[&str], timeout: Duration) -> bool {
    run_worktree_git_process(cwd, args, timeout, false).is_some_and(|(succeeded, _)| succeeded)
}

/// The real git for the plain reads (the rename pass asks a worktree's branch every minute while
/// its rename is due: CDXC:Git 2026-11-04 in platform/git_program.rs); Git for Windows' launcher
/// for everything that may run hooks, a credential helper or a script (`fetch`, `submodule`).
fn worktree_git_program(args: &[&str]) -> String {
    let reads = match args {
        ["symbolic-ref" | "rev-parse" | "for-each-ref", ..] => true,
        ["worktree", "list", ..] => true,
        _ => false,
    };
    if reads {
        crate::platform::git_program::git_for_reads()
    } else {
        "git".to_string()
    }
}

/// Runs `git` the way `run_worktree_git` describes: whether it exited 0, and the thread draining
/// its stdout when `keep_output` asked for one. `None` when `cwd` is empty or not a folder, git
/// could not start, its status could not be read, or it ran past `timeout`.
fn run_worktree_git_process(
    cwd: &str,
    args: &[&str],
    timeout: Duration,
    keep_output: bool,
) -> Option<(bool, Option<std::thread::JoinHandle<Vec<u8>>>)> {
    if cwd.trim().is_empty() || !Path::new(cwd).is_dir() {
        return None;
    }
    // The rename pass runs by itself; a fetch or submodule update is part of what the user started.
    let asked_by = match args {
        ["branch", "-m", ..] => AskedBy::Ghostex,
        _ => AskedBy::User,
    };
    let mut command = crate::platform::git_program::git_command_with(
        asked_by,
        &worktree_git_program(args),
        Path::new(cwd),
        args,
    );
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(if keep_output {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null());
    let mut tree = crate::platform::process::ProcessTree::spawn(&mut command).ok()?;
    let reader = tree.child().stdout.take().map(|mut stdout| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = stdout.read_to_end(&mut buffer);
            buffer
        })
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match tree.child().try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    tree.end();
                    break None;
                }
                std::thread::sleep(COMMAND_POLL_INTERVAL);
            }
            Err(_) => {
                tree.end();
                break None;
            }
        }
    };
    Some((status?.success(), reader))
}

/// The repository default branch, resolved by P3's shared rules (origin/HEAD →
/// origin/main|master → local main|master).
pub fn resolve_repository_default_branch(repository_path: &str) -> Option<DefaultBranch> {
    resolve_default_branch(&|args| {
        run_worktree_git(repository_path, args, WORKTREE_GIT_COMMAND_TIMEOUT)
    })
}

pub fn worktree_branch_exists(repository_path: &str, branch: &str) -> bool {
    run_worktree_git(
        repository_path,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
        WORKTREE_GIT_COMMAND_TIMEOUT,
    )
    .map(|value| !value.trim().is_empty())
    .unwrap_or(false)
}

/*
CDXC:Worktrees 2026-08-09-18:40:
`refs/heads/<x>` cannot be a ref while `refs/heads/<x>/…` holds refs, and vice
versa: with `test/board-batch` present, `git branch -m test/other test` fails with
`error: 'refs/heads/test/board-batch' exists; cannot create 'refs/heads/test'`
even though `git check-ref-format` passes `test` and no branch called `test`
exists. `-M` does not help — force cannot dissolve a ref namespace. So the only
way to give the user a sentence instead of a raw git failure is to probe both
directions before running the rename: does the target name have refs *under* it,
and is any *ancestor* of the target already a leaf ref. Returns the first
blocking refname with `refs/heads/` stripped.

The probe deliberately lives here rather than as a new `for-each-ref` git action:
that would be a general ref-listing primitive on the typed-operation surface, and
this needs exactly two bounded lookups.
*/
pub fn worktree_branch_namespace_blocker(repository_path: &str, branch: &str) -> Option<String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return None;
    }
    if let Some(found) = run_worktree_git(
        repository_path,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            &format!("refs/heads/{branch}/**"),
        ],
        WORKTREE_GIT_COMMAND_TIMEOUT,
    ) {
        let found = found.trim();
        if !found.is_empty() {
            return Some(
                found
                    .strip_prefix("refs/heads/")
                    .unwrap_or(found)
                    .to_string(),
            );
        }
    }
    /*
    The ancestor direction cannot reuse `for-each-ref`: git matches a pattern
    "completely or from the beginning up to a slash", so `refs/heads/test`
    happily returns `refs/heads/test/board-batch` and every namespaced name
    would report itself as its own blocker. Resolve each ancestor exactly.
    */
    let mut prefix = String::new();
    for component in branch.split('/').filter(|component| !component.is_empty()) {
        if prefix.is_empty() {
            prefix = component.to_string();
        } else {
            prefix = format!("{prefix}/{component}");
        }
        if prefix == branch {
            break;
        }
        if worktree_branch_exists(repository_path, &prefix) {
            return Some(prefix);
        }
    }
    None
}

/*
CDXC:Worktrees 2026-08-09-18:40:
`git worktree move` hard-refuses a worktree with POPULATED submodules
(`fatal: working trees containing submodules cannot be moved or removed`); an
uninitialised gitlink is fine. `mv` plus `git worktree repair` is not a
workaround — the top level repairs and the submodules do not, leaving a checkout
whose `git status` fails in a way the user will not notice for days. So detect
the condition and refuse with a sentence naming the fix. `submodule status`
prints one line per gitlink and prefixes uninitialised ones with `-`, which is
exactly the populated/not-populated split git itself refuses on.
*/
pub fn worktree_has_populated_submodules(worktree_path: &str) -> bool {
    let Some(status) = run_worktree_git(
        worktree_path,
        &["submodule", "status", "--recursive"],
        WORKTREE_GIT_COMMAND_TIMEOUT,
    ) else {
        return false;
    };
    status
        .lines()
        .filter(|line| !line.trim().is_empty())
        .any(|line| !line.starts_with('-'))
}

/*
CDXC:Worktrees 2026-08-09-18:40:
`git worktree move` refuses a locked worktree with
`fatal: cannot move a locked working tree`, and the override is `move -f -f`,
which this feature deliberately does not offer — a lock is someone saying "do not
touch this checkout". Read the lock straight off `worktree list --porcelain`,
whose per-worktree block carries a bare `locked` line (or `locked <reason>`),
rather than forwarding git's stderr — which typed-operation results do not carry
to the user anyway. The reason itself is deliberately dropped: the caller's
refusal is a fixed sentence, so this answers only whether a lock is there.
*/
pub fn worktree_is_locked(repository_path: &str, worktree_path: &str) -> bool {
    let Some(listing) = run_worktree_git(
        repository_path,
        &["worktree", "list", "--porcelain"],
        WORKTREE_GIT_COMMAND_TIMEOUT,
    ) else {
        return false;
    };
    let target = worktree_path.trim_end_matches('/');
    let mut in_target_block = false;
    for line in listing.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            in_target_block = path.trim().trim_end_matches('/') == target;
            continue;
        }
        if in_target_block && (line == "locked" || line.starts_with("locked ")) {
            return true;
        }
    }
    false
}

pub fn current_worktree_branch(worktree_path: &str) -> Option<String> {
    run_worktree_git(
        worktree_path,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        WORKTREE_GIT_COMMAND_TIMEOUT,
    )
    .map(|value| value.trim().to_string())
    .filter(|branch| !branch.is_empty())
}

/// `git fetch origin` in the repository the worktree will be cut from.
pub fn fetch_worktree_origin(repository_path: &str) -> bool {
    worktree_git_succeeds(
        repository_path,
        &["fetch", "origin"],
        WORKTREE_FETCH_COMMAND_TIMEOUT,
    )
}

/// The commit `origin/<base>` points at, which is what "start from origin"
/// means: base the new branch on the REMOTE tip, not on whatever the local
/// branch happens to be.
pub fn resolve_origin_base_commit(repository_path: &str, base_branch: &str) -> Option<String> {
    let short = base_branch_short_name(base_branch);
    if short.is_empty() {
        return None;
    }
    run_worktree_git(
        repository_path,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/origin/{short}^{{commit}}"),
        ],
        WORKTREE_GIT_COMMAND_TIMEOUT,
    )
    .map(|value| value.trim().to_string())
    .filter(|commit| !commit.is_empty())
}

/// Renames the branch checked out in a worktree. Returns false on any failure;
/// the caller leaves the marker untouched so the next pass can retry.
pub fn rename_worktree_branch(worktree_path: &str, from_branch: &str, to_branch: &str) -> bool {
    worktree_git_succeeds(
        worktree_path,
        &["branch", "-m", from_branch, to_branch],
        WORKTREE_GIT_COMMAND_TIMEOUT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn temp_branch_names_are_eight_lowercase_hex_characters() {
        for _ in 0..64 {
            let suffix = create_temp_branch_suffix();
            assert_eq!(suffix.len(), 8);
            assert!(suffix
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
            assert!(is_worktree_temp_branch(&temp_branch_name(&suffix)));
        }
    }

    #[test]
    fn only_the_exact_temp_shape_counts_as_a_temp_branch() {
        assert!(is_worktree_temp_branch("ghostex/0123abcd"));
        assert!(!is_worktree_temp_branch("ghostex/0123ABCD"));
        assert!(!is_worktree_temp_branch("ghostex/0123abc"));
        assert!(!is_worktree_temp_branch("ghostex/0123abcde"));
        assert!(!is_worktree_temp_branch("ghostex/my-fix"));
        assert!(!is_worktree_temp_branch("feature/0123abcd"));
        assert!(!is_worktree_temp_branch("main"));
    }

    #[test]
    fn managed_branches_cover_renamed_slugs_but_not_foreign_or_automation_branches() {
        assert!(is_managed_worktree_branch("ghostex/0123abcd"));
        assert!(is_managed_worktree_branch("ghostex/fix-the-login-test"));
        assert!(!is_managed_worktree_branch("ghostex/automation/abc"));
        assert!(!is_managed_worktree_branch("ghostex/Mixed-Case"));
        assert!(!is_managed_worktree_branch("ghostex/"));
        assert!(!is_managed_worktree_branch("main"));
        assert!(!is_managed_worktree_branch("release/1.0"));
    }

    #[test]
    fn worktree_directories_stay_siblings_named_after_the_project() {
        assert_eq!(
            worktree_directory_name("Ghostex", "0123abcd"),
            "Ghostex-0123abcd"
        );
        assert_eq!(
            worktree_directory_name("  ", "0123abcd"),
            "worktree-0123abcd"
        );
    }

    #[test]
    fn rename_folder_slugs_fold_separators_without_lowercasing() {
        /*
        CDXC:Worktrees 2026-08-09-18:40:
        Same table as `packages/shared/worktree-rename-name.test.ts` (deleted 2026-10-01). The daemon computes
        the destination folder itself, so if these two rules ever drift the
        modal's live preview stops describing the folder the user actually gets.
        */
        assert_eq!(
            worktree_rename_folder_slug("feat/kanban-assignee"),
            "feat-kanban-assignee"
        );
        assert_eq!(
            worktree_rename_folder_slug("feat/UI-Polish"),
            "feat-UI-Polish"
        );
        assert_eq!(worktree_rename_folder_slug("a-b_c.d"), "a-b_c.d");
        assert_eq!(worktree_rename_folder_slug("  feat/x  "), "feat-x");
        // The empty result is load-bearing: `worktree_rename_destination_path`
        // reads it as "this name cannot become a folder" and refuses the rename.
        assert_eq!(worktree_rename_folder_slug("🎉🎉"), "");
        let long = worktree_rename_folder_slug(
            "rewrite-the-entire-presentation-snapshot-projection-pipeline-for-sidebar",
        );
        assert!(long.len() <= RENAMED_BRANCH_SLUG_MAX_CHARS);
        assert!(!long.ends_with('-'));
        assert!(long.starts_with("rewrite-the-entire-presentation-snapshot"));
    }

    #[test]
    fn base_branch_short_names_drop_every_remote_prefix_form() {
        assert_eq!(base_branch_short_name("main"), "main");
        assert_eq!(base_branch_short_name("origin/main"), "main");
        assert_eq!(base_branch_short_name("refs/remotes/origin/main"), "main");
        assert_eq!(
            base_branch_short_name("refs/heads/release/1.0"),
            "release/1.0"
        );
    }

    #[test]
    fn slugs_are_lowercase_hyphenated_and_bounded() {
        assert_eq!(
            slugify_branch_title("Fix the flaky login test"),
            Some("fix-the-flaky-login-test".to_string())
        );
        assert_eq!(
            slugify_branch_title("  Add __CACHE__ v2!! "),
            Some("add-cache-v2".to_string())
        );
        assert_eq!(slugify_branch_title("🎉🎉"), None);
        assert_eq!(slugify_branch_title(""), None);
        let long = slugify_branch_title(
            "Rewrite the entire presentation snapshot projection pipeline for sidebar v2",
        )
        .expect("slug");
        assert!(long.len() <= RENAMED_BRANCH_SLUG_MAX_CHARS);
        assert!(!long.ends_with('-'));
        assert!(long.starts_with("rewrite-the-entire-presentation-snapshot"));
    }

    #[test]
    fn renamed_branches_get_a_numeric_suffix_when_the_obvious_name_is_taken() {
        let taken = |branch: &str| branch == "ghostex/fix-login" || branch == "ghostex/fix-login-2";
        assert_eq!(
            resolve_renamed_branch_name("Fix login", "ghostex/0123abcd", &|_| false),
            Some("ghostex/fix-login".to_string())
        );
        assert_eq!(
            resolve_renamed_branch_name("Fix login", "ghostex/0123abcd", &taken),
            Some("ghostex/fix-login-3".to_string())
        );
        assert_eq!(
            resolve_renamed_branch_name("🎉", "ghostex/0123abcd", &|_| false),
            None
        );
        assert_eq!(
            resolve_renamed_branch_name("fix login", "ghostex/fix-login", &|_| false),
            None
        );
        assert_eq!(
            resolve_renamed_branch_name("Fix login", "ghostex/0123abcd", &|_| true),
            None
        );
    }

    fn worktree_session(title: &str, marker: Value, title_source: &str) -> Value {
        json!({
            "projectId": "P1ab",
            "runtimeSettings": {
                "titleSource": title_source,
                WORKTREE_SESSION_RUNTIME_KEY: marker,
            },
            "sessionId": "G1ab",
            "title": title,
        })
    }

    fn temp_marker() -> Value {
        worktree_session_marker_value(
            "ghostex/0123abcd",
            "/repos/project-0123abcd",
            "Codex Session",
            "2026-07-29T00:00:00.000Z",
        )
    }

    #[test]
    fn a_real_title_on_a_temp_branch_plans_a_rename() {
        let plan =
            plan_worktree_branch_rename(&worktree_session("Fix login", temp_marker(), "generated"))
                .expect("plan");
        assert_eq!(plan.from_branch, "ghostex/0123abcd");
        assert_eq!(plan.title, "Fix login");
        assert_eq!(plan.worktree_path, "/repos/project-0123abcd");
        assert_eq!(plan.project_id, "P1ab");
        assert_eq!(plan.session_id, "G1ab");
    }

    #[test]
    fn placeholder_unchanged_already_renamed_and_foreign_branches_plan_nothing() {
        assert_eq!(
            plan_worktree_branch_rename(&worktree_session(
                "Fix login",
                temp_marker(),
                "placeholder"
            )),
            None,
            "a placeholder title source is not a real title"
        );
        assert_eq!(
            plan_worktree_branch_rename(&worktree_session(
                "Codex Session",
                temp_marker(),
                "generated"
            )),
            None,
            "the title gxserver created the row with is not a rename"
        );
        let mut renamed = temp_marker();
        renamed
            .as_object_mut()
            .expect("marker")
            .insert("renamedAt".to_string(), json!("2026-07-29T01:00:00.000Z"));
        assert_eq!(
            plan_worktree_branch_rename(&worktree_session("Fix login", renamed, "generated")),
            None,
            "a branch is renamed at most once"
        );
        let human_branch = worktree_session_marker_value(
            "feature/login",
            "/repos/project-0123abcd",
            "Codex Session",
            "2026-07-29T00:00:00.000Z",
        );
        assert_eq!(
            plan_worktree_branch_rename(&worktree_session("Fix login", human_branch, "generated")),
            None,
            "only branches gxserver minted are renamed"
        );
        assert_eq!(
            plan_worktree_branch_rename(&json!({
                "projectId": "P1ab",
                "sessionId": "G1ab",
                "title": "Fix login",
            })),
            None,
            "a session without the marker is not a worktree session"
        );
    }

    #[test]
    fn applying_a_rename_updates_the_marker_in_place() {
        let session = worktree_session("Fix login", temp_marker(), "generated");
        let runtime_settings = runtime_settings_with_renamed_worktree_branch(
            &session,
            "ghostex/fix-login",
            "2026-07-29T02:00:00.000Z",
        )
        .expect("runtime settings");
        let marker = runtime_settings
            .get(WORKTREE_SESSION_RUNTIME_KEY)
            .and_then(Value::as_object)
            .expect("marker");
        assert_eq!(marker.get("branch"), Some(&json!("ghostex/fix-login")));
        assert_eq!(
            marker.get("renamedAt"),
            Some(&json!("2026-07-29T02:00:00.000Z"))
        );
        assert_eq!(marker.get("initialTitle"), Some(&json!("Codex Session")));
        assert_eq!(
            runtime_settings.get("titleSource"),
            Some(&json!("generated")),
            "unrelated runtime settings survive"
        );
        assert_eq!(
            plan_worktree_branch_rename(&json!({
                "projectId": "P1ab",
                "runtimeSettings": Value::Object(runtime_settings),
                "sessionId": "G1ab",
                "title": "Fix login",
            })),
            None,
            "the updated marker is no longer due a rename"
        );
    }

    #[test]
    fn moving_a_worktree_marker_keeps_every_other_field() {
        let session = worktree_session("Fix login", temp_marker(), "generated");
        let runtime_settings =
            runtime_settings_with_moved_worktree_path(&session, "/repos/project-renamed", None)
                .expect("runtime settings");
        let marker = runtime_settings
            .get(WORKTREE_SESSION_RUNTIME_KEY)
            .and_then(Value::as_object)
            .expect("marker");
        assert_eq!(marker.get("path"), Some(&json!("/repos/project-renamed")));
        assert_eq!(marker.get("branch"), Some(&json!("ghostex/0123abcd")));
        assert_eq!(marker.get("initialTitle"), Some(&json!("Codex Session")));
        assert_eq!(
            marker.get("createdAt"),
            Some(&json!("2026-07-29T00:00:00.000Z"))
        );
        assert_eq!(
            runtime_settings.get("titleSource"),
            Some(&json!("generated")),
            "unrelated runtime settings survive"
        );
        assert_eq!(
            runtime_settings_with_moved_worktree_path(
                &json!({ "runtimeSettings": { "titleSource": "generated" } }),
                "/repos/project-renamed",
                None
            ),
            None,
            "a session without the marker has nothing to move"
        );
    }

    #[test]
    fn moving_a_marker_can_carry_the_branch_rename_in_the_same_pass() {
        let session = worktree_session("Fix login", temp_marker(), "generated");
        let runtime_settings = runtime_settings_with_moved_worktree_path(
            &session,
            "/repos/project-renamed",
            Some("feat/login"),
        )
        .expect("runtime settings");
        let marker = runtime_settings
            .get(WORKTREE_SESSION_RUNTIME_KEY)
            .and_then(Value::as_object)
            .expect("marker");
        assert_eq!(marker.get("path"), Some(&json!("/repos/project-renamed")));
        assert_eq!(marker.get("branch"), Some(&json!("feat/login")));
        assert_eq!(marker.get("initialTitle"), Some(&json!("Codex Session")));
    }

    #[test]
    fn a_moved_marker_still_plans_no_rename_for_a_human_branch() {
        /*
        CDXC:Worktrees 2026-08-09-18:40:
        Moving a worktree must not hand the auto-rename sweep a branch it never
        minted. A marker whose branch the user renamed by hand stays finished
        business after the move, and a marker moved onto a temp branch is still
        only due a rename because of the title, never because it moved.
        */
        let human_branch = worktree_session_marker_value(
            "feature/login",
            "/repos/project-0123abcd",
            "Codex Session",
            "2026-07-29T00:00:00.000Z",
        );
        let session = worktree_session("Fix login", human_branch, "generated");
        let runtime_settings =
            runtime_settings_with_moved_worktree_path(&session, "/repos/project-renamed", None)
                .expect("runtime settings");
        assert_eq!(
            plan_worktree_branch_rename(&json!({
                "projectId": "P1ab",
                "runtimeSettings": Value::Object(runtime_settings),
                "sessionId": "G1ab",
                "title": "Fix login",
            })),
            None,
            "only branches gxserver minted are renamed"
        );

        let temp_session = worktree_session("Fix login", temp_marker(), "generated");
        let moved = runtime_settings_with_moved_worktree_path(
            &temp_session,
            "/repos/project-renamed",
            None,
        )
        .expect("runtime settings");
        let plan = plan_worktree_branch_rename(&json!({
            "projectId": "P1ab",
            "runtimeSettings": Value::Object(moved),
            "sessionId": "G1ab",
            "title": "Fix login",
        }))
        .expect("plan");
        assert_eq!(
            plan.worktree_path, "/repos/project-renamed",
            "the sweep follows the worktree to its new folder"
        );
    }

    fn git_available() -> bool {
        Command::new("git")
            .arg("--version")
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    fn git(cwd: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .expect("git command");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn branch_helpers_read_and_rename_a_real_repository() {
        if !git_available() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("repo");
        std::fs::create_dir_all(&root).expect("repo dir");
        git(&root, &["init", "--quiet", "-b", "main"]);
        git(&root, &["config", "user.email", "tests@example.invalid"]);
        git(&root, &["config", "user.name", "Ghostex Tests"]);
        std::fs::write(root.join("README.md"), "hello\n").expect("readme");
        git(&root, &["add", "README.md"]);
        git(&root, &["commit", "--quiet", "-m", "initial"]);
        git(&root, &["checkout", "--quiet", "-b", "ghostex/0123abcd"]);

        let root_path = root.to_string_lossy().to_string();
        assert_eq!(
            current_worktree_branch(&root_path).as_deref(),
            Some("ghostex/0123abcd")
        );
        assert!(worktree_branch_exists(&root_path, "main"));
        assert!(!worktree_branch_exists(&root_path, "ghostex/fix-login"));
        assert_eq!(
            resolve_repository_default_branch(&root_path).map(|branch| branch.name),
            Some("main".to_string())
        );
        assert!(rename_worktree_branch(
            &root_path,
            "ghostex/0123abcd",
            "ghostex/fix-login"
        ));
        assert_eq!(
            current_worktree_branch(&root_path).as_deref(),
            Some("ghostex/fix-login")
        );
        assert!(!rename_worktree_branch(
            &root_path,
            "ghostex/0123abcd",
            "ghostex/fix-login"
        ));
        assert_eq!(
            resolve_origin_base_commit(&root_path, "main"),
            None,
            "a repository without an origin has no remote tip to start from"
        );
        assert_eq!(
            run_worktree_git(
                "/definitely/not/a/directory",
                &["status"],
                WORKTREE_GIT_COMMAND_TIMEOUT
            ),
            None
        );
    }

    #[test]
    fn ref_namespace_collisions_are_detected_in_both_directions() {
        /*
        CDXC:Worktrees 2026-08-09-18:40:
        This is the failure that produces a raw `fatal: branch rename failed`
        with no explanation: `test` is a legal ref name and no branch called
        `test` exists, yet git still refuses while `test/board-batch` does,
        because a ref cannot be both a leaf and a namespace. Both directions are
        checked here because both happen in practice.
        */
        if !git_available() {
            return;
        }
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("repo");
        std::fs::create_dir_all(&root).expect("repo dir");
        git(&root, &["init", "--quiet", "-b", "main"]);
        git(&root, &["config", "user.email", "tests@example.invalid"]);
        git(&root, &["config", "user.name", "Ghostex Tests"]);
        std::fs::write(root.join("README.md"), "hello\n").expect("readme");
        git(&root, &["add", "README.md"]);
        git(&root, &["commit", "--quiet", "-m", "initial"]);
        git(&root, &["branch", "test/board-batch"]);
        git(&root, &["branch", "leaf"]);

        let root_path = root.to_string_lossy().to_string();
        assert_eq!(
            worktree_branch_namespace_blocker(&root_path, "test").as_deref(),
            Some("test/board-batch"),
            "an existing ref under the target name blocks it"
        );
        assert_eq!(
            worktree_branch_namespace_blocker(&root_path, "leaf/child").as_deref(),
            Some("leaf"),
            "an ancestor that is already a leaf ref blocks it"
        );
        assert_eq!(
            worktree_branch_namespace_blocker(&root_path, "feat/login"),
            None,
            "an unrelated name is not blocked"
        );
        assert_eq!(
            worktree_branch_namespace_blocker(&root_path, "test/board-batch"),
            None,
            "the branch's own name is not its own blocker"
        );
        assert!(
            !worktree_has_populated_submodules(&root_path),
            "a repository with no gitlinks has nothing populated"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_status_only_git_keeps_its_success_when_a_leftover_holds_stdout() {
        let temp = tempfile::tempdir().expect("tempdir");
        let cwd = temp.path().to_string_lossy().into_owned();
        // A shell alias whose background child inherits git's stdout and outlives the reader grace.
        let args = ["-c", "alias.hold=!sleep 4 & true", "hold"];
        assert!(
            worktree_git_succeeds(&cwd, &args, WORKTREE_GIT_COMMAND_TIMEOUT),
            "a git that exited 0 succeeds even while a leftover holds its stdout"
        );
    }
}
