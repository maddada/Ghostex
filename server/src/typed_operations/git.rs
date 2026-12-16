use serde_json::{json, Map, Value};

use super::project_setup::count_project_file_lines;
use super::values::{
    display_unknown_value, normalize_git_branch_name, normalize_git_commit_message,
    normalize_git_ref, normalize_git_remote_name, normalize_relative_file_path,
    optional_relative_file_path, optional_relative_file_paths, required_relative_file_paths,
    run_process_command, typed_result, CommandSummary, ProcessCommand, TypedOperationContext,
    TypedOperationError,
};
use super::worktree::parse_git_branch_list;

pub(crate) async fn run_git_action(
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    let action = normalize_git_action(params.get("action"))?;
    match action.as_str() {
        "changesDiff" => {
            // Opening/refreshing the Changes view resets polling backoff so sidebar stats stay in
            // sync with what the user is actively inspecting.
            let cwd = context.cwd.clone();
            let _ = tokio::task::spawn_blocking(move || {
                crate::session_git_status::invalidate_git_caches_for_path(&cwd, false);
            })
            .await;
            return super::git_changes::changes_diff(params, context).await;
        }
        "changesRevert" => {
            let result = super::git_changes::changes_revert(params, context).await;
            let cwd = context.cwd.clone();
            let _ = tokio::task::spawn_blocking(move || {
                crate::session_git_status::invalidate_git_caches_for_path(&cwd, false);
            })
            .await;
            return result;
        }
        "changesRefs" => return super::git_changes::changes_refs(params, context).await,
        "repoStates" => {
            let cwd = context.cwd.clone();
            return tokio::task::spawn_blocking(move || {
                crate::multi_repo::changes::repo_states(&cwd)
            })
            .await
            .map_err(|error| TypedOperationError::dependency_unavailable(error.to_string()));
        }
        _ => {}
    }
    if action == "countFileLines" {
        let file_paths = optional_relative_file_paths(params.get("filePaths"))?;
        // Reads whole files: off the async worker.
        let cwd = context.cwd.clone();
        let (line_count, counted_files) =
            tokio::task::spawn_blocking(move || count_project_file_lines(&cwd, &file_paths))
                .await
                .map_err(|error| {
                    TypedOperationError::dependency_unavailable(error.to_string())
                })??;
        return Ok(json!({
            "action": action,
            "countedFiles": counted_files,
            "exitCode": 0,
            "stderr": "",
            "stdout": line_count.to_string(),
        }));
    }
    let mut params = params.clone();
    if action == "addAll" {
        let file_paths = optional_relative_file_paths(params.get("filePaths"))?;
        if !file_paths.is_empty() {
            let stageable = retain_stageable_file_paths(file_paths, context).await?;
            if stageable.is_empty() {
                return Ok(json!({
                    "action": action,
                    "exitCode": 0,
                    "stderr": "",
                    "stdout": "",
                }));
            }
            params.insert("filePaths".to_string(), json!(stageable));
        }
    }
    let command = build_git_command(&action, &params, &context.cwd)?;
    let output = run_process_command(&command, context).await?;
    if let Some(include_common_dir) = git_action_invalidation_scope(&action) {
        let cwd = context.cwd.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::session_git_status::invalidate_git_caches_for_path(&cwd, include_common_dir);
        })
        .await;
    }
    let mut result = typed_result(&action, &command, output);
    if action == "listBranches" && result.get("exitCode").and_then(Value::as_i64) == Some(0) {
        let stdout = result
            .get("stdout")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        result.as_object_mut().expect("result object").insert(
            "branches".to_string(),
            Value::Array(parse_git_branch_list(&stdout)),
        );
    }
    Ok(result)
}

/// Returns `Some(include_common_dir)` when `action` mutates working tree or Git refs so polling
/// caches immediately reflect user-triggered Git actions.
fn git_action_invalidation_scope(action: &str) -> Option<bool> {
    match action {
        "addAll" => Some(false),
        "commit"
        | "checkout"
        | "checkoutNewBranch"
        | "switchBranch"
        | "switchNewBranch"
        | "switchTrackBranch"
        | "deleteLocalBranch"
        | "deleteLocalBranchForce"
        | "deleteRemoteBranch"
        | "merge"
        | "pullFastForward"
        | "push"
        | "pushSetUpstreamCurrent"
        | "pushSetUpstream" => Some(true),
        _ => None,
    }
}

/// CDXC:Git 2026-09-30 WHY: A deletion that is already staged (`D ` in status) exists neither on disk nor in the index, so `git add -A -- <path>` fails with "pathspec did not match" and the commit reported that the reviewed files changed again. Such paths have nothing left to stage; drop them before `git add` and keep every path that is on disk or still in the index.
async fn retain_stageable_file_paths(
    file_paths: Vec<String>,
    context: &TypedOperationContext,
) -> Result<Vec<String>, TypedOperationError> {
    let cwd = std::path::Path::new(&context.cwd);
    let missing = file_paths
        .iter()
        .filter(|path| cwd.join(path).symlink_metadata().is_err())
        .cloned()
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(file_paths);
    }
    let mut args = vec!["ls-files".to_string(), "-z".to_string(), "--".to_string()];
    args.extend(missing.iter().cloned());
    let command = ProcessCommand::new("git", args, context.cwd.as_str())
        .with_env("GIT_LITERAL_PATHSPECS", "1")
        .with_preserved_stdout_whitespace();
    let output = run_process_command(&command, context).await?;
    if output.exit_code != 0 {
        return Ok(file_paths);
    }
    let indexed = output
        .stdout
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .collect::<Vec<_>>();
    Ok(file_paths
        .into_iter()
        .filter(|path| {
            !missing.contains(path)
                || indexed.iter().any(|entry| {
                    *entry == path
                        || entry
                            .strip_prefix(path.as_str())
                            .is_some_and(|rest| rest.starts_with('/'))
                })
        })
        .collect())
}

pub(crate) fn build_git_command(
    action: &str,
    params: &Map<String, Value>,
    cwd: &str,
) -> Result<ProcessCommand, TypedOperationError> {
    let command = match action {
        "addAll" => {
            let files = optional_relative_file_paths(params.get("filePaths"))?;
            let mut args = vec!["add".to_string(), "-A".to_string()];
            let result_command = if files.is_empty() {
                None
            } else {
                args.push("--".to_string());
                args.extend(files.clone());
                Some(CommandSummary {
                    args: vec![
                        "add".to_string(),
                        "-A".to_string(),
                        "--".to_string(),
                        format!("<{} files>", files.len()),
                    ],
                    cwd: cwd.to_string(),
                    executable: "git".to_string(),
                })
            };
            let command = ProcessCommand::new("git", args, cwd).with_result_command(result_command);
            if files.is_empty() {
                command
            } else {
                command.with_env("GIT_LITERAL_PATHSPECS", "1")
            }
        }
        // The reads the titlebar state polls (`branch`, `statusPorcelain`, `listUntracked`, `upstreamCounts`,
        // `listRemotes`, `getOriginRemoteUrl`) start the real git, not Git for Windows' launcher
        // (CDXC:Git 2026-11-04 in platform/git_program.rs; still one launcher start each on 2026-11-05).
        "branch" => ProcessCommand::new(
            crate::platform::git_program::git_for_reads(),
            vec!["branch", "--show-current"],
            cwd,
        ),
        // CDXC:Git 2026-11-30 WHY:
        // `git checkout <name>` with nothing after the name reads a name that is no branch but is a file or folder as "restore this path": it drops the uncommitted edits under it, exits 0 and stays on the same branch (review of PR #934). The closing `--` says the name is a ref, so a path is refused and nothing is touched.
        "checkout" => ProcessCommand::new(
            "git",
            vec![
                "checkout".to_string(),
                normalize_git_ref(params.get("branch"), "branch")?,
                "--".to_string(),
            ],
            cwd,
        ),
        // A chat's or a new chat's branch switch (server/worktree_ops/session_branch.rs and
        // folder_branch.rs). `git switch` only ever takes a branch: a path, a tag, a commit or a
        // full ref name such as `refs/heads/main` is refused instead of restoring files or
        // leaving the folder off a branch. A remote branch with no local copy still gets one.
        "switchBranch" => ProcessCommand::new(
            "git",
            vec![
                "switch".to_string(),
                normalize_git_branch_name(params.get("branch"), "branch", false)?,
            ],
            cwd,
        ),
        // A remote branch with no local copy yet, named with its remote (`origin/docs`): the
        // local branch `docs` is made tracking that one. Naming the remote is what lets a branch
        // that two remotes have (`origin/docs` and `upstream/docs`, the usual fork setup) be
        // picked; by its bare name git refuses to guess between them.
        "switchTrackBranch" => ProcessCommand::new(
            "git",
            vec![
                "switch".to_string(),
                "--track".to_string(),
                normalize_git_branch_name(params.get("branch"), "branch", false)?,
            ],
            cwd,
        ),
        "switchNewBranch" => ProcessCommand::new(
            "git",
            vec![
                "switch".to_string(),
                "-c".to_string(),
                normalize_git_branch_name(params.get("branch"), "branch", true)?,
            ],
            cwd,
        ),
        "checkoutNewBranch" => ProcessCommand::new(
            "git",
            vec![
                "checkout".to_string(),
                "-b".to_string(),
                normalize_git_ref(params.get("branch"), "branch")?,
            ],
            cwd,
        ),
        "deleteLocalBranch" => {
            let branch = normalize_git_ref(params.get("branch"), "branch")?;
            ProcessCommand::new(
                "git",
                vec![
                    "branch".to_string(),
                    "-d".to_string(),
                    "--".to_string(),
                    branch,
                ],
                cwd,
            )
            .with_result_args(vec!["branch", "-d", "--", "<branch>"])
        }
        /*
        CDXC:Worktrees 2026-07-29-00:00:
        Rolling back a half-created worktree session, and force-removing a
        worktree the user chose to discard, both have to delete a branch that
        `git branch -d` refuses because it is unmerged — which is exactly the
        state a discarded attempt is in. Kept as its own allowlisted action so
        the safe delete stays the default everywhere else.
        */
        "deleteLocalBranchForce" => {
            let branch = normalize_git_ref(params.get("branch"), "branch")?;
            ProcessCommand::new(
                "git",
                vec![
                    "branch".to_string(),
                    "-D".to_string(),
                    "--".to_string(),
                    branch,
                ],
                cwd,
            )
            .with_result_args(vec!["branch", "-D", "--", "<branch>"])
        }
        "deleteRemoteBranch" => {
            let remote = normalize_git_remote_name(params.get("remoteName"))?;
            let branch = normalize_git_ref(params.get("branch"), "branch")?;
            ProcessCommand::new(
                "git",
                vec!["push".to_string(), remote, "--delete".to_string(), branch],
                cwd,
            )
            .with_result_args(vec!["push", "<remote>", "--delete", "<branch>"])
        }
        "diff" => {
            let mut args = vec!["diff".to_string(), "--".to_string()];
            args.extend(optional_relative_file_path(params.get("filePath"))?);
            ProcessCommand::new("git", args, cwd)
        }
        "diffCached" => ProcessCommand::new("git", vec!["diff", "--cached"], cwd),
        /*
        CDXC:Git 2026-06-24-16:11:
        GPUI blank commit-message generation needs staged diff text for exactly
        the review-approved file set. Keep this as an allowlisted cached-diff
        action with path validation and redacted file-count command metadata
        instead of exposing a free-form git command or logging file paths.
        */
        "diffCachedFiles" => {
            let files = required_relative_file_paths(params.get("filePaths"))?;
            let mut args = vec![
                "diff".to_string(),
                "--cached".to_string(),
                "--no-ext-diff".to_string(),
                "--".to_string(),
            ];
            args.extend(files.clone());
            ProcessCommand::new("git", args, cwd)
                .with_result_command(Some(CommandSummary {
                    args: vec![
                        "diff".to_string(),
                        "--cached".to_string(),
                        "--no-ext-diff".to_string(),
                        "--".to_string(),
                        format!("<{} files>", files.len()),
                    ],
                    cwd: cwd.to_string(),
                    executable: "git".to_string(),
                }))
                .with_env("GIT_LITERAL_PATHSPECS", "1")
        }
        "diffCachedNoExt" => ProcessCommand::new(
            "git",
            vec![
                "diff".to_string(),
                "--cached".to_string(),
                "--no-ext-diff".to_string(),
                "--".to_string(),
                normalize_relative_file_path(params.get("filePath"))?,
            ],
            cwd,
        ),
        "diffCachedStat" => ProcessCommand::new("git", vec!["diff", "--cached", "--stat"], cwd),
        "diffCachedStatFiles" => {
            let files = required_relative_file_paths(params.get("filePaths"))?;
            let mut args = vec![
                "diff".to_string(),
                "--cached".to_string(),
                "--stat".to_string(),
                "--".to_string(),
            ];
            args.extend(files.clone());
            ProcessCommand::new("git", args, cwd)
                .with_result_command(Some(CommandSummary {
                    args: vec![
                        "diff".to_string(),
                        "--cached".to_string(),
                        "--stat".to_string(),
                        "--".to_string(),
                        format!("<{} files>", files.len()),
                    ],
                    cwd: cwd.to_string(),
                    executable: "git".to_string(),
                }))
                .with_env("GIT_LITERAL_PATHSPECS", "1")
        }
        "diffNoExt" => ProcessCommand::new(
            "git",
            vec![
                "diff".to_string(),
                "--no-ext-diff".to_string(),
                "--".to_string(),
                normalize_relative_file_path(params.get("filePath"))?,
            ],
            cwd,
        ),
        "diffNoIndexAgainstNull" => ProcessCommand::new(
            "git",
            vec![
                "diff".to_string(),
                "--no-index".to_string(),
                "--no-ext-diff".to_string(),
                "--".to_string(),
                "/dev/null".to_string(),
                normalize_relative_file_path(params.get("filePath"))?,
            ],
            cwd,
        ),
        /*
        CDXC:Git 2026-11-04 WHY:
        The sidebar polls this for every visible project header. Without `--ignore-submodules=dirty`
        git checks every submodule's work tree only to print `0 0 <path>` for one with uncommitted
        work inside it, which adds no line: in a repository with nine submodules that was about three
        times the CPU of the diff (0.38 s against 0.13 s, measured 2026-11-04, issues-1027/macos-perf).
        A submodule moved to another commit still counts. `--no-optional-locks` keeps a poll from
        rewriting the index (and from contending with the user's own git over its lock).
        */
        "diffNumstat" => ProcessCommand::new(
            crate::platform::git_program::git_for_reads(),
            vec![
                "--no-optional-locks",
                "diff",
                "--numstat",
                "--ignore-submodules=dirty",
                "HEAD",
            ],
            cwd,
        ),
        "getOriginRemoteUrl" => ProcessCommand::new(
            crate::platform::git_program::git_for_reads(),
            vec!["remote", "get-url", "origin"],
            cwd,
        ),
        "isInsideWorkTree" => ProcessCommand::new(
            crate::platform::git_program::git_for_reads(),
            vec!["rev-parse", "--is-inside-work-tree"],
            cwd,
        ),
        "isUntrackedFile" => ProcessCommand::new(
            "git",
            vec![
                "ls-files".to_string(),
                "--others".to_string(),
                "--exclude-standard".to_string(),
                "--".to_string(),
                normalize_relative_file_path(params.get("filePath"))?,
            ],
            cwd,
        ),
        "list" => ProcessCommand::new(
            "git",
            vec![
                "ls-files",
                "--cached",
                "--modified",
                "--others",
                "--exclude-standard",
            ],
            cwd,
        ),
        "listBranches" => {
            /*
            CDXC:Worktrees 2026-06-24-11:32:
            Add Worktree needs an explicit base-branch picker. Keep branch
            discovery inside the gxserver typed Git boundary, include local and
            remote-tracking refs, and parse structured metadata server-side so
            UI clients do not shell out or parse raw Git output.
            */
            ProcessCommand::new(
                "git",
                vec![
                    "for-each-ref",
                    "--format=%(refname:short)%09%(refname)%09%(HEAD)",
                    "refs/heads",
                    "refs/remotes",
                ],
                cwd,
            )
        }
        "listRemotes" => ProcessCommand::new(
            crate::platform::git_program::git_for_reads(),
            vec!["remote"],
            cwd,
        ),
        "listUntracked" => ProcessCommand::new(
            crate::platform::git_program::git_for_reads(),
            vec!["ls-files", "--others", "--exclude-standard", "-z"],
            cwd,
        ),
        "status" => ProcessCommand::new("git", vec!["status", "--short", "--branch"], cwd),
        "statusPorcelain" => {
            let mut args = vec!["--no-optional-locks", "status", "--porcelain"];
            // CDXC:Git 2026-12-03 WHY: a repo whose submodules are read on their own (a project
            // with submodules, project_git_state.rs) skips their insides here: plain `git status`
            // walks every submodule's files, untracked ones too. A submodule at another commit
            // than the one recorded still shows.
            if params.get("ignoreDirtySubmodules").and_then(Value::as_bool) == Some(true) {
                args.push("--ignore-submodules=dirty");
            }
            ProcessCommand::new(crate::platform::git_program::git_for_reads(), args, cwd)
                .with_preserved_stdout_whitespace()
        }
        "statusPorcelainZ" => ProcessCommand::new(
            crate::platform::git_program::git_for_reads(),
            vec!["--no-optional-locks", "status", "--porcelain", "-z"],
            cwd,
        )
        .with_preserved_stdout_whitespace(),
        "upstreamCounts" => ProcessCommand::new(
            crate::platform::git_program::git_for_reads(),
            vec!["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
            cwd,
        ),
        "merge" => ProcessCommand::new(
            "git",
            vec![
                "merge".to_string(),
                normalize_git_ref(params.get("branch"), "branch")?,
            ],
            cwd,
        ),
        "commit" => {
            let message = normalize_git_commit_message(
                params.get("messageSubject"),
                params.get("messageBody"),
            )?;
            let mut args = vec!["commit".to_string()];
            if params.get("noVerify").and_then(Value::as_bool) == Some(true) {
                args.push("--no-verify".to_string());
            }
            args.extend(["-F".to_string(), "-".to_string()]);
            let result_args = args
                .iter()
                .map(|arg| {
                    if arg == "-" {
                        "<stdin>".to_string()
                    } else {
                        arg.clone()
                    }
                })
                .collect();
            ProcessCommand::new("git", args, cwd)
                .with_result_command(Some(CommandSummary {
                    args: result_args,
                    cwd: cwd.to_string(),
                    executable: "git".to_string(),
                }))
                .with_stdin(message)
        }
        "pullFastForward" => {
            /*
            CDXC:Git 2026-06-19-14:38:
            The titlebar remote-sync workflow must update the current branch only through Git's fast-forward pull contract. Rust keeps the typed operation to `git pull --ff-only` so merge, rebase, dirty-worktree, and divergent-history failures remain visible to callers instead of being hidden by fallback behavior.
            */
            ProcessCommand::new("git", vec!["pull", "--ff-only"], cwd)
        }
        "push" => ProcessCommand::new("git", vec!["push"], cwd),
        /*
        CDXC:Git 2026-06-24-17:47:
        Remote GPUI push parity must not send renderer-observed branch names as mutation authority. Push the current HEAD to origin with upstream tracking so gxserver/Git derive the branch from the checked-out repository state.
        */
        "pushSetUpstreamCurrent" => ProcessCommand::new(
            "git",
            vec![
                "push".to_string(),
                "-u".to_string(),
                "origin".to_string(),
                "HEAD".to_string(),
            ],
            cwd,
        ),
        "pushSetUpstream" => ProcessCommand::new(
            "git",
            vec![
                "push".to_string(),
                "-u".to_string(),
                "origin".to_string(),
                normalize_git_ref(params.get("branch"), "branch")?,
            ],
            cwd,
        ),
        "remoteBranchExists" => {
            let remote = normalize_git_remote_name(params.get("remoteName"))?;
            let branch = normalize_git_ref(params.get("branch"), "branch")?;
            ProcessCommand::new(
                "git",
                vec![
                    "ls-remote".to_string(),
                    "--exit-code".to_string(),
                    "--heads".to_string(),
                    remote,
                    branch,
                ],
                cwd,
            )
            .with_result_args(vec![
                "ls-remote",
                "--exit-code",
                "--heads",
                "<remote>",
                "<branch>",
            ])
        }
        "verifyRef" => ProcessCommand::new(
            "git",
            vec![
                "rev-parse".to_string(),
                "--verify".to_string(),
                normalize_git_ref(params.get("ref"), "ref")?,
            ],
            cwd,
        ),
        _ => {
            return Err(TypedOperationError::bad_request(format!(
                "Unsupported Git action: {action}"
            )))
        }
    };
    Ok(command)
}

pub(crate) fn normalize_git_action(input: Option<&Value>) -> Result<String, TypedOperationError> {
    let action = input.and_then(Value::as_str).unwrap_or("undefined");
    match action {
        "addAll"
        | "branch"
        | "changesDiff"
        | "changesRevert"
        | "changesRefs"
        | "repoStates"
        | "commit"
        | "countFileLines"
        | "checkout"
        | "checkoutNewBranch"
        | "switchBranch"
        | "switchNewBranch"
        | "switchTrackBranch"
        | "deleteLocalBranch"
        | "deleteLocalBranchForce"
        | "deleteRemoteBranch"
        | "diff"
        | "diffCached"
        | "diffCachedFiles"
        | "diffCachedStatFiles"
        | "diffCachedNoExt"
        | "diffCachedStat"
        | "diffNoExt"
        | "diffNoIndexAgainstNull"
        | "diffNumstat"
        | "getOriginRemoteUrl"
        | "isInsideWorkTree"
        | "isUntrackedFile"
        | "list"
        | "listBranches"
        | "listRemotes"
        | "listUntracked"
        | "merge"
        | "pullFastForward"
        | "push"
        | "pushSetUpstreamCurrent"
        | "pushSetUpstream"
        | "remoteBranchExists"
        | "status"
        | "statusPorcelain"
        | "statusPorcelainZ"
        | "upstreamCounts"
        | "verifyRef" => Ok(action.to_string()),
        _ => Err(TypedOperationError::bad_request(format!(
            "Unsupported Git action: {}",
            display_unknown_value(input)
        ))),
    }
}
