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
use serde_json::{json, Map, Value};

use super::values::{
    normalize_relative_file_path, run_process_command, CommandOutput, ProcessCommand,
    TypedOperationContext, TypedOperationError,
};
use crate::session_git_status::{resolve_default_branch, run_git_probe_command};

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

async fn git(
    context: &TypedOperationContext,
    args: Vec<String>,
    preserve_stdout: bool,
) -> Result<CommandOutput, TypedOperationError> {
    let mut command = ProcessCommand::new("git", args, context.cwd.as_str())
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

async fn git_text(context: &TypedOperationContext, list: &[&str]) -> Option<String> {
    let output = git(context, args(list), false).await.ok()?;
    (output.exit_code == 0)
        .then(|| output.stdout.trim().to_string())
        .filter(|text| !text.is_empty())
}

async fn resolve_base(
    context: &TypedOperationContext,
    scope: &ChangesScope,
) -> Result<Option<ChangesBase>, TypedOperationError> {
    if git_text(context, &["rev-parse", "--is-inside-work-tree"])
        .await
        .as_deref()
        != Some("true")
    {
        return Ok(None);
    }
    let head = git_text(context, &["rev-parse", "--verify", "--quiet", "HEAD"]).await;
    let branch = git_text(context, &["symbolic-ref", "--quiet", "--short", "HEAD"]).await;
    let cwd = context.cwd.clone();
    let default_branch = tokio::task::spawn_blocking(move || {
        resolve_default_branch(&move |args: &[&str]| run_git_probe_command(&cwd, args))
    })
    .await
    .ok()
    .flatten();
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

fn untracked_diff_args(path: &str) -> Vec<String> {
    args(&[
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-index",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--",
        "/dev/null",
        path,
    ])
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
        if code.starts_with('R') || code.starts_with('C') {
            // The original path follows as its own entry.
            entries.next();
        }
        if code == "??" {
            untracked.push(path.clone());
        }
        changed.push(path);
    }
    (changed, untracked)
}

pub(crate) async fn changes_diff(
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    // CDXC:MultiRepo 2026-11-27: a folder with several repos reads each on its own and joins
    // them (multi_repo/changes.rs); `singleRepo` is that per-repo read.
    if params.get("singleRepo").and_then(Value::as_bool) != Some(true) {
        if let Some(set) = crate::multi_repo::multi_repo_set(&context.cwd) {
            return crate::multi_repo::changes::multi_repo_diff(params, context, &set).await;
        }
    }
    let scope = ChangesScope::read(params)?;
    let ignore_whitespace = params.get("ignoreWhitespace").and_then(Value::as_bool) == Some(true);
    let Some(base) = resolve_base(context, &scope).await? else {
        return Ok(json!({ "action": "changesDiff", "exitCode": 0, "isRepo": false }));
    };
    let diff = git(
        context,
        diff_args(&base, ignore_whitespace, false, None),
        true,
    )
    .await?;
    let mut truncated = diff.error.is_some();
    let mut patch = diff.stdout;
    let status = git(
        context,
        args(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ]),
        true,
    )
    .await?;
    let (uncommitted, mut untracked) = parse_status_paths(&status.stdout);
    // One commit is what it changed then; today's untracked files are not part of it.
    if base.head_rev.is_some() {
        untracked.clear();
    }
    let mut too_large = Vec::new();
    for path in untracked.iter().take(MAX_UNTRACKED_FILES) {
        if patch.len() >= MAX_PATCH_BYTES {
            truncated = true;
            break;
        }
        let size = std::fs::metadata(std::path::Path::new(&context.cwd).join(path))
            .map(|meta| meta.len())
            .unwrap_or(0);
        if size > MAX_UNTRACKED_FILE_BYTES {
            too_large.push(path.clone());
            continue;
        }
        let output = git(context, untracked_diff_args(path), true).await?;
        // `--no-index` exits 1 when the files differ, which is always here.
        if output.stdout.trim().is_empty() {
            continue;
        }
        if !patch.is_empty() && !patch.ends_with('\n') {
            patch.push('\n');
        }
        patch.push_str(&output.stdout);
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
        return Ok(json!({ "action": "changesRefs", "exitCode": 0, "isRepo": false }));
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

pub(crate) async fn changes_revert(
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    if params.get("singleRepo").and_then(Value::as_bool) != Some(true) {
        if let Some(set) = crate::multi_repo::multi_repo_set(&context.cwd) {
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
            let output = git(context, untracked_diff_args(&path), true).await?;
            let (_, hunks) = split_hunks(&output.stdout);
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
    let output = run_process_command(&command, context).await?;
    if output.exit_code != 0 {
        return Err(TypedOperationError::bad_request(format!(
            "Git could not revert this change: {}",
            output.stderr.lines().next().unwrap_or("the file changed")
        )));
    }
    // A staged copy of the change would still be committed; put the index back to HEAD for this
    // file (the working tree keeps everything else).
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
