//! The Changes view's two Git actions: `changesDiff` reads every changed file of a project as one
//! patch for a scope, and `changesRevert` undoes one file or one hunk of it in the working tree.
//!
//! CDXC:Changes 2026-10-25 WHY:
//! Both actions compute the diff themselves from the scope's base so a revert only ever undoes a
//! hunk gxserver itself would show: the client names the file and the hunk text it saw, and a hunk
//! that no longer matches is refused instead of guessed at. "Against main" diffs the working tree
//! against `merge-base(<default branch>, HEAD)` (on the default branch itself, against HEAD), the
//! same base Session details' Changes count uses (`probe_git_status_with`); "Uncommitted" diffs it
//! against HEAD. Untracked files are part of both, as new files, because they are what an agent
//! most often adds. Renames are not detected (`-M`): a renamed file is a deletion and an addition,
//! so every hunk the view shows can be reverted on its own path.
//!
//! CDXC:Changes 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5407 "Diff against a chosen branch or one commit", Build now; confirmed 3 Dec, Q5845 "The Changes view compares against any branch you pick, or shows one commit on its own"). Two more scopes: "branch" diffs the working tree against `merge-base(<picked branch>, HEAD)`, the way Whole branch does against the default branch (untracked files included); "commit" shows one commit against its first parent (a root commit against the empty tree) and never the working tree, so it cannot be reverted from. `changesRefs` lists the branches and this branch's commits to pick from.
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Map, Value};

use super::values::{
    normalize_relative_file_path, run_process_command, CommandOutput, ProcessCommand,
    TypedOperationContext, TypedOperationError,
};
use crate::session_git_status::DefaultBranch;

/// Git's empty tree: the base of a repository with no commit yet.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Untracked files past this many are left out of the patch (build output nobody ignored).
const MAX_UNTRACKED_FILES: usize = 300;
/// An untracked file larger than this is listed without its contents.
const MAX_UNTRACKED_FILE_BYTES: u64 = 1024 * 1024;
/// The whole patch the view receives.
const MAX_PATCH_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
enum ChangesScope {
    AgainstMain,
    Uncommitted,
    /// Against `merge-base(<branch>, HEAD)`.
    Branch(String),
    /// One commit against its first parent.
    Commit(String),
}

/// A branch or commit name a client sent, refused when git could read it as an option.
fn ref_param(params: &Map<String, Value>, key: &str) -> Result<String, TypedOperationError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.starts_with('-') && !name.contains(".."))
        .map(str::to_string)
        .ok_or_else(|| refuse(&format!("Pass {key}.")))
}

impl ChangesScope {
    fn read(params: &Map<String, Value>) -> Result<Self, TypedOperationError> {
        Ok(match params.get("scope").and_then(Value::as_str) {
            Some("uncommitted") => Self::Uncommitted,
            Some("branch") => Self::Branch(ref_param(params, "compareBranch")?),
            Some("commit") => Self::Commit(ref_param(params, "commit")?),
            _ => Self::AgainstMain,
        })
    }

    fn name(&self) -> &'static str {
        match self {
            Self::AgainstMain => "main",
            Self::Uncommitted => "uncommitted",
            Self::Branch(_) => "branch",
            Self::Commit(_) => "commit",
        }
    }
}

/// What a scope compares the working tree against.
struct ChangesBase {
    /// A commit (or the empty tree) to pass to `git diff`.
    rev: String,
    /// The other side when it is a commit rather than the working tree (the "commit" scope).
    head_rev: Option<String>,
    /// What the toolbar names it: the default branch, or `HEAD`.
    label: String,
    branch: Option<String>,
    default_branch: Option<String>,
}

#[crate::one_copy]
async fn git(
    context: &TypedOperationContext,
    args: Vec<String>,
    preserve_stdout: bool,
) -> Result<CommandOutput, TypedOperationError> {
    let mut command = ProcessCommand::new(
        crate::platform::git_program::git_for_reads(),
        args,
        context.cwd.as_str(),
    )
    .with_env("GIT_OPTIONAL_LOCKS", "0")
    .with_env("GIT_TERMINAL_PROMPT", "0")
    .with_env("GIT_LITERAL_PATHSPECS", "1");
    if preserve_stdout {
        command = command.with_preserved_stdout_whitespace();
    }
    run_process_command(&command, context).await
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| arg.to_string()).collect()
}

#[crate::one_copy]
async fn git_text(context: &TypedOperationContext, list: &[&str]) -> Option<String> {
    let output = git(context, args(list), false).await.ok()?;
    (output.exit_code == 0)
        .then(|| output.stdout.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// Resolves the repository's default branch in a single `git for-each-ref` spawn, matching
/// `session_git_status::resolve_default_branch`'s precedence (`origin/HEAD` -> `origin/main` ->
/// `origin/master` -> `main` -> `master`).
async fn resolve_default_branch_fast(context: &TypedOperationContext) -> Option<DefaultBranch> {
    let output = git(
        context,
        args(&[
            "for-each-ref",
            "--format=%(refname)%09%(symref:short)",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
            "refs/remotes/origin/master",
            "refs/heads/main",
            "refs/heads/master",
        ]),
        false,
    )
    .await
    .ok()?;
    if output.exit_code != 0 {
        return None;
    }
    let mut has_origin_main = false;
    let mut has_origin_master = false;
    let mut has_main = false;
    let mut has_master = false;
    for line in output.stdout.lines() {
        let (refname, symref) = line.split_once('\t').unwrap_or((line, ""));
        match refname.trim() {
            "refs/remotes/origin/HEAD" => {
                if let Some(name) = symref
                    .trim()
                    .strip_prefix("origin/")
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                {
                    return Some(DefaultBranch {
                        name: name.to_string(),
                        git_ref: format!("refs/remotes/origin/{name}"),
                    });
                }
            }
            "refs/remotes/origin/main" => has_origin_main = true,
            "refs/remotes/origin/master" => has_origin_master = true,
            "refs/heads/main" => has_main = true,
            "refs/heads/master" => has_master = true,
            _ => {}
        }
    }
    if has_origin_main {
        return Some(DefaultBranch {
            name: "main".to_string(),
            git_ref: "refs/remotes/origin/main".to_string(),
        });
    }
    if has_origin_master {
        return Some(DefaultBranch {
            name: "master".to_string(),
            git_ref: "refs/remotes/origin/master".to_string(),
        });
    }
    if has_main {
        return Some(DefaultBranch {
            name: "main".to_string(),
            git_ref: "refs/heads/main".to_string(),
        });
    }
    if has_master {
        return Some(DefaultBranch {
            name: "master".to_string(),
            git_ref: "refs/heads/master".to_string(),
        });
    }
    None
}

#[crate::one_copy]
async fn resolve_base(
    context: &TypedOperationContext,
    scope: &ChangesScope,
) -> Result<Option<ChangesBase>, TypedOperationError> {
    let (inside, head, branch, default_branch) = tokio::join!(
        git_text(context, &["rev-parse", "--is-inside-work-tree"]),
        git_text(context, &["rev-parse", "--verify", "--quiet", "HEAD"]),
        git_text(context, &["symbolic-ref", "--quiet", "--short", "HEAD"]),
        resolve_default_branch_fast(context),
    );
    if inside.as_deref() != Some("true") {
        return Ok(None);
    }
    if let ChangesScope::Commit(name) = scope {
        let Some(commit) = git_text(
            context,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{name}^{{commit}}"),
            ],
        )
        .await
        else {
            return Err(refuse(&format!("{name} is not a commit here.")));
        };
        let parent = git_text(
            context,
            &["rev-parse", "--verify", "--quiet", &format!("{commit}^1")],
        )
        .await
        .unwrap_or_else(|| EMPTY_TREE.to_string());
        let short = git_text(context, &["rev-parse", "--short", &commit])
            .await
            .unwrap_or_else(|| commit.chars().take(7).collect());
        return Ok(Some(ChangesBase {
            rev: parent,
            head_rev: Some(commit),
            label: short,
            branch,
            default_branch: default_branch.map(|branch| branch.name),
        }));
    }
    let Some(head) = head else {
        return Ok(Some(ChangesBase {
            rev: EMPTY_TREE.to_string(),
            head_rev: None,
            label: "HEAD".to_string(),
            branch,
            default_branch: default_branch.map(|branch| branch.name),
        }));
    };
    if let ChangesScope::Branch(name) = scope {
        let Some(base) = git_text(context, &["merge-base", name.as_str(), "HEAD"]).await else {
            return Err(refuse(&format!(
                "{name} shares no history with this branch, or is not a branch here."
            )));
        };
        return Ok(Some(ChangesBase {
            rev: base,
            head_rev: None,
            label: name.clone(),
            branch,
            default_branch: default_branch.map(|branch| branch.name),
        }));
    }
    let merge_base = match (&default_branch, scope) {
        (Some(default), ChangesScope::AgainstMain)
            if branch.as_deref() != Some(default.name.as_str()) =>
        {
            git_text(context, &["merge-base", default.git_ref.as_str(), "HEAD"]).await
        }
        _ => None,
    };
    let (rev, label) = match (merge_base, &default_branch) {
        (Some(base), Some(default)) => (base, default.name.clone()),
        _ => (head, "HEAD".to_string()),
    };
    Ok(Some(ChangesBase {
        rev,
        head_rev: None,
        label,
        branch,
        default_branch: default_branch.map(|branch| branch.name),
    }))
}

fn diff_args(
    base: &ChangesBase,
    ignore_whitespace: bool,
    binary: bool,
    path: Option<&str>,
) -> Vec<String> {
    let mut list = args(&[
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    if ignore_whitespace {
        list.push("-w".to_string());
    }
    // A submodule's uncommitted files are its own changes; only its new pointer is the parent's.
    list.push("--ignore-submodules=dirty".to_string());
    if binary {
        list.push("--binary".to_string());
    }
    list.push(base.rev.clone());
    if let Some(head) = &base.head_rev {
        list.push(head.clone());
    }
    list.push("--".to_string());
    if let Some(path) = path {
        list.push(path.to_string());
    }
    list
}

enum UntrackedDiff {
    Patch(String),
    TooLarge,
    Skip,
}

/// Formats one untracked file as a unified diff against `/dev/null` in pure Rust, matching
/// `git diff --no-index -- /dev/null <path>` without spawning a `git` process per file.
/// Used by both `changesDiff` and `changesRevert` so revert hunk matching stays identical.
fn format_untracked_file_diff(root: &Path, path: &str) -> UntrackedDiff {
    let full = root.join(path);
    let Ok(meta) = std::fs::symlink_metadata(&full) else {
        return UntrackedDiff::Skip;
    };
    if meta.file_type().is_symlink() {
        let Ok(target) = std::fs::read_link(&full) else {
            return UntrackedDiff::Skip;
        };
        let target = target.to_string_lossy();
        return UntrackedDiff::Patch(format!(
            "diff --git a/{path} b/{path}\nnew file mode 120000\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+{target}\n\\ No newline at end of file\n"
        ));
    }
    if !meta.file_type().is_file() {
        return UntrackedDiff::Skip;
    }
    if meta.len() > MAX_UNTRACKED_FILE_BYTES {
        return UntrackedDiff::TooLarge;
    }
    let Ok(bytes) = std::fs::read(&full) else {
        return UntrackedDiff::Skip;
    };
    if bytes.len() as u64 > MAX_UNTRACKED_FILE_BYTES {
        return UntrackedDiff::TooLarge;
    }
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 != 0 {
            "100755"
        } else {
            "100644"
        }
    };
    #[cfg(not(unix))]
    let mode = "100644";

    if bytes.is_empty() {
        return UntrackedDiff::Patch(format!(
            "diff --git a/{path} b/{path}\nnew file mode {mode}\n"
        ));
    }
    // Git's `buffer_is_binary` heuristic: a NUL byte in the first 8000 bytes.
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return UntrackedDiff::Patch(format!(
            "diff --git a/{path} b/{path}\nnew file mode {mode}\nBinary files /dev/null and b/{path} differ\n"
        ));
    }
    let text = String::from_utf8_lossy(&bytes);
    let ends_with_newline = text.ends_with('\n');
    let line_count = text.bytes().filter(|&b| b == b'\n').count() + usize::from(!ends_with_newline);
    let mut out = String::with_capacity(bytes.len() + line_count + path.len() * 3 + 128);
    use std::fmt::Write;
    let _ = writeln!(out, "diff --git a/{path} b/{path}");
    let _ = writeln!(out, "new file mode {mode}");
    out.push_str("--- /dev/null\n");
    let _ = writeln!(out, "+++ b/{path}");
    if line_count == 1 {
        out.push_str("@@ -0,0 +1 @@\n");
    } else {
        let _ = writeln!(out, "@@ -0,0 +1,{line_count} @@");
    }
    for line in text.split_inclusive('\n') {
        out.push('+');
        out.push_str(line);
        if !line.ends_with('\n') {
            out.push('\n');
        }
    }
    if !ends_with_newline {
        out.push_str("\\ No newline at end of file\n");
    }
    UntrackedDiff::Patch(out)
}

/// Deterministic 64-bit hex fingerprint of a `changesDiff` answer, covering every field clients
/// render so a poll with `ifNoneMatch` can skip sending megabytes of unchanged patch JSON.
pub(crate) fn fingerprint_changes_answer(answer: &Value) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let hash_str = |hasher: &mut std::collections::hash_map::DefaultHasher, key: &str| {
        key.hash(hasher);
        answer.get(key).and_then(Value::as_str).hash(hasher);
    };
    let hash_bool = |hasher: &mut std::collections::hash_map::DefaultHasher, key: &str| {
        key.hash(hasher);
        answer.get(key).and_then(Value::as_bool).hash(hasher);
    };
    let hash_str_list = |hasher: &mut std::collections::hash_map::DefaultHasher, key: &str| {
        key.hash(hasher);
        if let Some(items) = answer.get(key).and_then(Value::as_array) {
            items.len().hash(hasher);
            for item in items {
                item.as_str().hash(hasher);
            }
        }
    };
    hash_str(&mut hasher, "scope");
    hash_str(&mut hasher, "base");
    hash_str(&mut hasher, "baseLabel");
    hash_str(&mut hasher, "commit");
    hash_str(&mut hasher, "branch");
    hash_str(&mut hasher, "defaultBranch");
    hash_bool(&mut hasher, "onDefaultBranch");
    hash_bool(&mut hasher, "truncated");
    hash_str(&mut hasher, "patch");
    hash_str_list(&mut hasher, "uncommittedPaths");
    hash_str_list(&mut hasher, "untrackedPaths");
    hash_str_list(&mut hasher, "tooLargePaths");
    if let Some(repos) = answer.get("repos").and_then(Value::as_array) {
        "repos".hash(&mut hasher);
        repos.len().hash(&mut hasher);
        for repo in repos {
            repo.get("name").and_then(Value::as_str).hash(&mut hasher);
            repo.get("rel").and_then(Value::as_str).hash(&mut hasher);
            repo.get("branch").and_then(Value::as_str).hash(&mut hasher);
            repo.get("baseLabel")
                .and_then(Value::as_str)
                .hash(&mut hasher);
            repo.get("defaultBranch")
                .and_then(Value::as_str)
                .hash(&mut hasher);
            repo.get("onDefaultBranch")
                .and_then(Value::as_bool)
                .hash(&mut hasher);
            repo.get("files").and_then(Value::as_u64).hash(&mut hasher);
            repo.get("toMerge")
                .and_then(Value::as_u64)
                .hash(&mut hasher);
        }
    }
    format!("{:016x}", hasher.finish())
}

pub(crate) fn unchanged_response(fingerprint: &str) -> Value {
    json!({
        "action": "changesDiff",
        "exitCode": 0,
        "isRepo": true,
        "unchanged": true,
        "fingerprint": fingerprint,
    })
}

pub(crate) fn requested_if_none_match(params: &Map<String, Value>) -> Option<&str> {
    params
        .get("ifNoneMatch")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

#[derive(Clone)]
pub(crate) struct CachedChangesAnswer {
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) meta_stamp: u64,
    pub(crate) fingerprint: String,
    pub(crate) answer: Value,
}

#[cfg(any(windows, target_os = "macos"))]
fn changes_diff_cache(
) -> &'static crate::platform::folder_watch::ChangeGatedCache<Arc<CachedChangesAnswer>> {
    static CACHE: std::sync::OnceLock<
        crate::platform::folder_watch::ChangeGatedCache<Arc<CachedChangesAnswer>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| crate::platform::folder_watch::ChangeGatedCache::named("changesDiff"))
}

#[cfg(any(windows, target_os = "macos"))]
fn changes_in_flight_lock(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let Ok(mut locks) = LOCKS.get_or_init(Default::default).lock() else {
        return Arc::new(tokio::sync::Mutex::new(()));
    };
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    locks.entry(key.to_string()).or_default().clone()
}

pub(crate) fn invalidate_changes_diff_cache(cwd: &str) {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let prefix = format!("{cwd}\n");
        changes_diff_cache().invalidate_prefix(&prefix);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = cwd;
}

/// Runs `compute` behind the change-gated `changesDiff` cache (on macOS and Windows, verified by
/// `git_meta_stamp` across `repo_paths`) and handles `ifNoneMatch` without cloning the full patch
/// on an unchanged hit.
pub(crate) async fn cached_changes_diff<F, Fut>(
    root_cwd: &str,
    cache_variant: &str,
    repo_paths: &[PathBuf],
    params: &Map<String, Value>,
    compute: F,
) -> Result<Value, TypedOperationError>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<Value, TypedOperationError>>,
{
    let if_none_match = requested_if_none_match(params);
    #[cfg(any(windows, target_os = "macos"))]
    {
        use crate::platform::folder_watch::{
            all_worktrees_under, git_meta_stamp, GitFolders, Look, MAX_WATCH_START_WAIT,
        };
        let root_path = PathBuf::from(root_cwd);
        let repos_for_check = repo_paths.to_vec();
        let watchable = tokio::task::spawn_blocking({
            let root = root_path.clone();
            let repos = repos_for_check.clone();
            move || {
                let refs: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
                all_worktrees_under(&root, &refs)
            }
        })
        .await
        .unwrap_or(false);

        if watchable {
            let cache = changes_diff_cache();
            let key = format!("{root_cwd}\n{cache_variant}");
            let lock = (!cache.unwatched(&key)).then(|| changes_in_flight_lock(&key));
            let _guard = match &lock {
                Some(lock) => Some(lock.lock().await),
                None => None,
            };

            let stamp_now = {
                let root = root_path.clone();
                let repos = repos_for_check.clone();
                tokio::task::spawn_blocking(move || {
                    let refs: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
                    git_meta_stamp(&refs, Some(&root))
                })
                .await
                .ok()
                .flatten()
            };

            let ticket = match cache.look_watched(&key, &root_path, GitFolders::WithSharedRefs) {
                Look::Kept(cached) if stamp_now == Some(cached.meta_stamp) => {
                    if if_none_match == Some(cached.fingerprint.as_str()) {
                        return Ok(unchanged_response(&cached.fingerprint));
                    }
                    return Ok(cached.answer.clone());
                }
                Look::Kept(_) => {
                    // Metadata changed before the folder watch delivered its batch; re-read.
                    cache.invalidate_prefix(&key);
                    match cache.look_watched(&key, &root_path, GitFolders::WithSharedRefs) {
                        Look::Read(ticket) => Some(ticket),
                        _ => None,
                    }
                }
                Look::Read(ticket) => Some(ticket),
                Look::Start(claim) => {
                    let start = tokio::task::spawn_blocking(move || claim.start());
                    tokio::time::timeout(MAX_WATCH_START_WAIT, start)
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten()
                }
                Look::Starting => None,
            };

            let mut answer = compute().await?;
            if answer.get("isRepo").and_then(Value::as_bool) != Some(true) {
                return Ok(answer);
            }
            let fp = fingerprint_changes_answer(&answer);
            answer["fingerprint"] = Value::String(fp.clone());
            if let (Some(ticket), Some(before)) = (ticket, stamp_now) {
                let after = {
                    let root = root_path.clone();
                    let repos = repos_for_check;
                    tokio::task::spawn_blocking(move || {
                        let refs: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
                        git_meta_stamp(&refs, Some(&root))
                    })
                    .await
                    .ok()
                    .flatten()
                };
                if after == Some(before) {
                    cache.remember(
                        &key,
                        ticket,
                        Arc::new(CachedChangesAnswer {
                            meta_stamp: before,
                            fingerprint: fp.clone(),
                            answer: answer.clone(),
                        }),
                    );
                }
            }
            if if_none_match == Some(fp.as_str()) {
                return Ok(unchanged_response(&fp));
            }
            return Ok(answer);
        }
    }

    let _ = (root_cwd, cache_variant, repo_paths);
    let mut answer = compute().await?;
    if answer.get("isRepo").and_then(Value::as_bool) != Some(true) {
        return Ok(answer);
    }
    let fp = fingerprint_changes_answer(&answer);
    answer["fingerprint"] = Value::String(fp.clone());
    if if_none_match == Some(fp.as_str()) {
        return Ok(unchanged_response(&fp));
    }
    Ok(answer)
}

fn changes_cache_variant(scope: &ChangesScope, ignore_whitespace: bool, extra: &str) -> String {
    let scope_key = match scope {
        ChangesScope::AgainstMain => "main".to_string(),
        ChangesScope::Uncommitted => "uncommitted".to_string(),
        ChangesScope::Branch(branch) => format!("branch:{branch}"),
        ChangesScope::Commit(commit) => format!("commit:{commit}"),
    };
    format!("{scope_key}\t{ignore_whitespace}\t{extra}")
}

/// `git status --porcelain -z`: every path with uncommitted work, the new name of a rename.
fn parse_status_paths(stdout: &str) -> (Vec<String>, Vec<String>) {
    let mut changed = Vec::new();
    let mut untracked = Vec::new();
    let mut entries = stdout.split('\0').filter(|entry| !entry.is_empty());
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let code = &entry[..2];
        let path = entry[3..].to_string();
        if code.contains(['R', 'C']) {
            // The original path follows as its own entry, for a rename the index holds (`R `) and
            // for one only the worktree has (` R`, after `git add -N`).
            entries.next();
        }
        if code == "??" {
            untracked.push(path.clone());
        }
        changed.push(path);
    }
    (changed, untracked)
}

async fn invalidate_git_polling_for_paths(paths: Vec<String>) {
    let _ = tokio::task::spawn_blocking(move || {
        for path in paths {
            crate::session_git_status::invalidate_git_caches_for_path(&path, false);
        }
    })
    .await;
}

#[crate::one_copy]
pub(crate) async fn changes_diff(
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    // CDXC:MultiRepo 2026-11-27: a folder with several repos reads each on its own and joins
    // them (multi_repo/changes.rs); `singleRepo` is that per-repo read.
    let single_repo = params.get("singleRepo").and_then(Value::as_bool) == Some(true);
    if !single_repo {
        // With the project's extra folders' repos (multi_repo/extras.rs).
        let key = crate::multi_repo::extras::key_for_cwd(&context.projects, &context.cwd);
        if let Some(set) = crate::multi_repo::multi_repo_set(&key) {
            // Opening/refreshing the Changes view resets polling backoff across every repo in the
            // resolved multi-repo set so sidebar stats stay in sync with what the user inspects.
            let mut paths = Vec::with_capacity(set.repos.len() + 1);
            paths.push(context.cwd.clone());
            paths.extend(set.repos.iter().map(|repo| repo.path.clone()));
            invalidate_git_polling_for_paths(paths).await;
            return crate::multi_repo::changes::multi_repo_diff(params, context, &set).await;
        }
        invalidate_git_polling_for_paths(vec![context.cwd.clone()]).await;
    }
    let scope = ChangesScope::read(params)?;
    let ignore_whitespace = params.get("ignoreWhitespace").and_then(Value::as_bool) == Some(true);
    if single_repo {
        return changes_diff_single_uncached(&scope, ignore_whitespace, context).await;
    }
    let variant = changes_cache_variant(&scope, ignore_whitespace, "single");
    let repos = [PathBuf::from(&context.cwd)];
    cached_changes_diff(&context.cwd, &variant, &repos, params, || {
        changes_diff_single_uncached(&scope, ignore_whitespace, context)
    })
    .await
}

/// `patch` without the tab Git puts after a name with a space in `--- a/…` and `+++ b/…`. The apps
/// (phones already installed too) read the rest of that line as the file's path, and with the tab
/// it never matched `uncommittedPaths`, so the file could not be picked for a commit. Hunk lines,
/// which can start the same way, stay as they are.
fn plain_header_paths(patch: String) -> String {
    if !patch.contains("\t\n") {
        return patch;
    }
    let mut out = String::with_capacity(patch.len());
    let mut in_header = false;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            in_header = true;
        } else if line.starts_with("@@") {
            in_header = false;
        }
        match line.strip_suffix("\t\n") {
            Some(name)
                if in_header && (line.starts_with("--- a/") || line.starts_with("+++ b/")) =>
            {
                out.push_str(name);
                out.push('\n');
            }
            _ => out.push_str(line),
        }
    }
    out
}

#[crate::one_copy]
async fn changes_diff_single_uncached(
    scope: &ChangesScope,
    ignore_whitespace: bool,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    let Some(base) = resolve_base(context, scope).await? else {
        return Ok(not_a_repository("changesDiff"));
    };
    let (diff, status) = tokio::try_join!(
        git(
            context,
            diff_args(&base, ignore_whitespace, false, None),
            true,
        ),
        git(
            context,
            args(&[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=dirty",
            ]),
            true,
        ),
    )?;
    let mut truncated = diff.error.is_some();
    let mut patch = plain_header_paths(diff.stdout);
    let (uncommitted, mut untracked) = parse_status_paths(&status.stdout);
    // One commit is what it changed then; today's untracked files are not part of it.
    if base.head_rev.is_some() {
        untracked.clear();
    }
    let mut too_large = Vec::new();
    if !untracked.is_empty() {
        let cwd = PathBuf::from(&context.cwd);
        let initial_patch_len = patch.len();
        let candidates: Vec<String> = untracked
            .iter()
            .take(MAX_UNTRACKED_FILES)
            .cloned()
            .collect();
        let (untracked_patch, batch_too_large, batch_truncated) =
            tokio::task::spawn_blocking(move || {
                let mut added = String::new();
                let mut large = Vec::new();
                let mut cut = false;
                for path in &candidates {
                    if initial_patch_len + added.len() >= MAX_PATCH_BYTES {
                        cut = true;
                        break;
                    }
                    match format_untracked_file_diff(&cwd, path) {
                        UntrackedDiff::Patch(text) => {
                            if !added.is_empty() && !added.ends_with('\n') {
                                added.push('\n');
                            }
                            added.push_str(&text);
                        }
                        UntrackedDiff::TooLarge => large.push(path.clone()),
                        UntrackedDiff::Skip => {}
                    }
                }
                (added, large, cut)
            })
            .await
            .map_err(|error| TypedOperationError::dependency_unavailable(error.to_string()))?;
        truncated |= batch_truncated;
        too_large = batch_too_large;
        if !untracked_patch.is_empty() {
            if !patch.is_empty() && !patch.ends_with('\n') {
                patch.push('\n');
            }
            patch.push_str(&untracked_patch);
        }
    }
    if untracked.len() > MAX_UNTRACKED_FILES {
        truncated = true;
    }
    if patch.len() > MAX_PATCH_BYTES {
        truncated = true;
        let mut end = MAX_PATCH_BYTES;
        while !patch.is_char_boundary(end) {
            end -= 1;
        }
        // Keep whole files only.
        let cut = patch[..end]
            .rfind("\ndiff --git ")
            .map_or(end, |index| index + 1);
        patch.truncate(cut);
    }
    Ok(json!({
        "action": "changesDiff",
        "exitCode": 0,
        "isRepo": true,
        "scope": scope.name(),
        "base": base.rev,
        "baseLabel": base.label,
        "commit": base.head_rev,
        "branch": base.branch,
        "defaultBranch": base.default_branch,
        "onDefaultBranch": base.branch.is_some() && base.branch == base.default_branch,
        "patch": patch,
        "truncated": truncated,
        "uncommittedPaths": uncommitted,
        "untrackedPaths": untracked,
        "testPaths": test_paths(&patch, &too_large),
        "tooLargePaths": too_large,
    }))
}

/// The answer for a folder that is no repository, or that cannot be read because this computer has
/// no Git at all (a fresh Windows install), which `gitMissing` tells apart for the clients that
/// know it.
pub(crate) fn not_a_repository(action: &str) -> Value {
    let mut answer = json!({ "action": action, "exitCode": 0, "isRepo": false });
    if crate::platform::live_path::find("git", &[]).is_none() {
        answer["gitMissing"] = json!(true);
    }
    answer
}

/// Branches listed by `changesRefs`, most recently committed first.
const MAX_REF_BRANCHES: usize = 200;
/// Commits listed by `changesRefs`.
const MAX_REF_COMMITS: usize = 50;

/// What the Changes compare picker offers: every local and remote branch, most recently committed
/// first, and this branch's own commits (since it left the default branch; on the default branch
/// its latest ones), newest first.
pub(crate) async fn changes_refs(
    _params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    let Some(base) = resolve_base(context, &ChangesScope::AgainstMain).await? else {
        return Ok(not_a_repository("changesRefs"));
    };
    let current = base.branch.clone();
    let listed = git(
        context,
        args(&[
            "for-each-ref",
            "--sort=-committerdate",
            &format!("--count={MAX_REF_BRANCHES}"),
            "--format=%(refname:short)%09%(refname)",
            "refs/heads",
            "refs/remotes",
        ]),
        false,
    )
    .await?;
    let branches: Vec<Value> = listed
        .stdout
        .lines()
        .filter_map(|line| line.split_once('\t'))
        // `origin/HEAD` (and a bare remote name) only points at another branch.
        .filter(|(_, full)| !full.ends_with("/HEAD"))
        .filter(|(name, _)| Some(*name) != current.as_deref())
        .map(|(name, full)| json!({ "name": name, "remote": full.starts_with("refs/remotes/") }))
        .collect();
    let range = if base.rev != EMPTY_TREE
        && git_text(context, &["rev-parse", "--verify", "--quiet", "HEAD"])
            .await
            .as_deref()
            != Some(base.rev.as_str())
    {
        format!("{}..HEAD", base.rev)
    } else {
        "HEAD".to_string()
    };
    let log = git(
        context,
        args(&[
            "log",
            &format!("-n{MAX_REF_COMMITS}"),
            "--format=%H%x1f%h%x1f%s%x1f%an%x1f%cI",
            &range,
            "--",
        ]),
        false,
    )
    .await?;
    let commits: Vec<Value> = log
        .stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\u{1f}');
            Some(json!({
                "sha": parts.next()?,
                "short": parts.next()?,
                "subject": parts.next()?,
                "author": parts.next()?,
                "date": parts.next()?,
            }))
        })
        .collect();
    Ok(json!({
        "action": "changesRefs",
        "exitCode": 0,
        "isRepo": true,
        "branch": current,
        "defaultBranch": base.default_branch,
        "branches": branches,
        "commits": commits,
    }))
}

/// The answer's files that are tests (gx-core's `is_test_file`), for a client that hides them and
/// has no copy of the rule (the phone).
fn test_paths(patch: &str, too_large: &[String]) -> Vec<String> {
    patch
        .lines()
        .filter_map(|line| line.strip_prefix("diff --git "))
        .filter_map(|rest| rest.find(" b/").map(|index| &rest[index + 3..]))
        .chain(too_large.iter().map(String::as_str))
        .filter(|path| ghostex_gx_core::test_files::is_test_file(path))
        .map(str::to_string)
        .collect()
}

/// A file patch's header (everything before its first hunk) and its hunks, each with its header
/// line and the lines under it.
fn split_hunks(patch: &str) -> (String, Vec<String>) {
    let mut header = String::new();
    let mut hunks: Vec<String> = Vec::new();
    for line in patch.split_inclusive('\n') {
        if line.starts_with("@@") {
            hunks.push(line.to_string());
        } else if let Some(hunk) = hunks.last_mut() {
            hunk.push_str(line);
        } else {
            header.push_str(line);
        }
    }
    (header, hunks)
}

fn refuse(message: &str) -> TypedOperationError {
    TypedOperationError::bad_request(message.to_string())
}

#[crate::one_copy]
pub(crate) async fn changes_revert(
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    if params.get("singleRepo").and_then(Value::as_bool) != Some(true) {
        // With the project's extra folders' repos (multi_repo/extras.rs).
        let key = crate::multi_repo::extras::key_for_cwd(&context.projects, &context.cwd);
        if let Some(set) = crate::multi_repo::multi_repo_set(&key) {
            return crate::multi_repo::changes::multi_repo_revert(params, context, &set).await;
        }
    }
    let scope = ChangesScope::read(params)?;
    if matches!(scope, ChangesScope::Commit(_)) {
        return Err(refuse(
            "A single commit is shown as it was; switch to Whole branch to revert a change.",
        ));
    }
    let ignore_whitespace = params.get("ignoreWhitespace").and_then(Value::as_bool) == Some(true);
    let path = normalize_relative_file_path(params.get("filePath"))?;
    let hunk = params
        .get("hunk")
        .and_then(Value::as_str)
        .filter(|hunk| !hunk.trim().is_empty());
    let Some(base) = resolve_base(context, &scope).await? else {
        return Err(refuse("This folder is not a Git repository."));
    };
    let tracked = git(
        context,
        args(&["ls-files", "--error-unmatch", "--", &path]),
        false,
    )
    .await?
    .exit_code
        == 0;
    let in_base = git(
        context,
        args(&["cat-file", "-e", &format!("{}:{}", base.rev, path)]),
        false,
    )
    .await?
    .exit_code
        == 0;
    if !tracked && !in_base {
        // An untracked file is one new-file hunk: reverting it, or that hunk, deletes it.
        if let Some(hunk) = hunk {
            let root = PathBuf::from(&context.cwd);
            let rel = path.clone();
            let diff_text = tokio::task::spawn_blocking(move || {
                match format_untracked_file_diff(&root, &rel) {
                    UntrackedDiff::Patch(text) => text,
                    _ => String::new(),
                }
            })
            .await
            .unwrap_or_default();
            let (_, hunks) = split_hunks(&diff_text);
            if !hunks
                .iter()
                .any(|candidate| candidate.trim_end() == hunk.trim_end())
            {
                return Err(refuse(
                    "This change is no longer in the file. Refresh and try again.",
                ));
            }
        }
        let full = std::path::Path::new(&context.cwd).join(&path);
        std::fs::remove_file(&full).map_err(|error| {
            TypedOperationError::dependency_unavailable(format!("Could not delete {path}: {error}"))
        })?;
        invalidate_changes_diff_cache(&context.cwd);
        invalidate_git_polling_for_paths(vec![context.cwd.clone()]).await;
        return Ok(json!({ "action": "changesRevert", "exitCode": 0, "deleted": true }));
    }
    let file_patch = git(
        context,
        diff_args(&base, ignore_whitespace, hunk.is_none(), Some(&path)),
        true,
    )
    .await?
    .stdout;
    if file_patch.trim().is_empty() {
        return Err(refuse("This file has no changes left to revert."));
    }
    let patch = match hunk {
        None => file_patch,
        Some(hunk) => {
            let (header, hunks) = split_hunks(&file_patch);
            let Some(found) = hunks
                .into_iter()
                .find(|candidate| candidate.trim_end() == hunk.trim_end())
            else {
                return Err(refuse(
                    "This change is no longer in the file. Refresh and try again.",
                ));
            };
            let mut patch = header;
            patch.push_str(&found);
            if !patch.ends_with('\n') {
                patch.push('\n');
            }
            patch
        }
    };
    let mut apply = args(&["apply", "-R", "--whitespace=nowarn"]);
    if ignore_whitespace {
        apply.push("--ignore-whitespace".to_string());
    }
    let command = ProcessCommand::new("git", apply, context.cwd.as_str())
        .with_env("GIT_TERMINAL_PROMPT", "0")
        .with_stdin(patch);
    let output = run_process_command(&command, context).await;
    let result: Result<Value, TypedOperationError> = async {
        let output = output?;
        if output.exit_code != 0 {
            return Err(TypedOperationError::bad_request(format!(
                "Git could not revert this change: {}",
                output.stderr.lines().next().unwrap_or("the file changed")
            )));
        }
        // A staged copy of the change would still be committed; put the index back to HEAD for
        // this file (the working tree keeps everything else).
        if tracked {
            let staged = git(
                context,
                args(&["diff", "--cached", "--quiet", "--", &path]),
                false,
            )
            .await?
            .exit_code
                != 0;
            if staged {
                git(context, args(&["reset", "-q", "--", &path]), false).await?;
            }
        }
        Ok(json!({ "action": "changesRevert", "exitCode": 0, "deleted": false }))
    }
    .await;
    // Always invalidate the Changes diff cache and polling backoff for the target checkout once
    // `git apply -R` has been invoked, including error returns after a partial modification.
    invalidate_changes_diff_cache(&context.cwd);
    invalidate_git_polling_for_paths(vec![context.cwd.clone()]).await;
    result
}

#[cfg(test)]
mod test_paths_tests {
    use super::test_paths;

    #[test]
    fn the_answer_lists_its_test_files() {
        let patch = "diff --git a/src/lib.rs b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/src/lib_test.go b/src/lib_test.go\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/tests/it.rs b/tests/it.rs\n";
        assert_eq!(
            test_paths(
                patch,
                &["fixtures/big.json".to_string(), "big.bin".to_string()]
            ),
            ["src/lib_test.go", "tests/it.rs", "fixtures/big.json"]
        );
    }
}
