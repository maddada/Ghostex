use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::toolchain::require_system_bd;

use super::values::{
    command_summary_json, display_unknown_value, normalize_issue_id, normalize_required_text,
    nullish_value_to_string, resolve_path_against, run_process_command, typed_result,
    value_to_string, CommandOutput, ProcessCommand, StringOrElse, TypedOperationContext,
    TypedOperationError,
};

const BEADS_BOARD_RESPONSE_LIMIT_BYTES: usize = 4 * 1024 * 1024;
const BEADS_BOARD_ROW_LIMIT: usize = 5_000;
const BEADS_GIT_HOOK_NAMES: [&str; 3] = ["pre-commit", "post-merge", "post-checkout"];

#[derive(Clone, Copy, Debug)]
pub(crate) struct BeadsBoardLimits {
    pub(crate) response_limit_bytes: usize,
    pub(crate) row_limit: usize,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct BeadsLabelCount {
    count: usize,
    label: String,
}

pub(crate) async fn run_beads_action(
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    let action = normalize_beads_action(params.get("action"))?;
    crate::beads_view::run_beads_action_in_workspace(&action, params, context).await
}

/// One Beads action as one bd process, with no workspace lock or cache: the path every action
/// took before the Beads view, kept for the cases the workspace cache does not cover (no bd, no
/// workspace) and called by it under the workspace lock.
#[crate::one_copy]
pub(crate) async fn run_beads_action_direct(
    action: &str,
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    if action == "boardHiddenColumnsSet" {
        return super::beads_view_actions::run_board_hidden_columns_set(params, context).await;
    }
    if action == "storageExists" {
        let exists = match require_system_bd() {
            Ok(bd) => matches!(
                resolve_beads_workspace(&resolve_beads_cwd(context), &bd.executable_path, context)
                    .await,
                BeadsWorkspace::Workspace(_)
            ),
            Err(_) => false,
        };
        return Ok(json!({
            "action": action,
            "exitCode": if exists { 0 } else { 1 },
            "stderr": "",
            "stdout": if exists { "true" } else { "false" },
        }));
    }
    /*
    CDXC:ProjectBoard 2026-06-22-01:09:
    server must match the TypeScript Beads execution contract: every subprocess-backed Project Board action runs with BD_JSON_ENVELOPE=1, failed board reads still return an empty `issues` array for UI consumers, and board parsing uses the same bounded JSON response rules.
    */
    let command = beads_action_command(action, params, context)?;
    let output = run_process_command(&command, context).await?;
    finish_beads_action(action, &command, output)
}

/// The bd command an action runs, with bd's JSON envelope on.
pub(crate) fn beads_action_command(
    action: &str,
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<ProcessCommand, TypedOperationError> {
    Ok(build_beads_command(action, params, context)?.with_env("BD_JSON_ENVELOPE", "1"))
}

/// Turns one bd process's output into the action's reply. The Beads view's cache builds the
/// replies it stores with this same function, so a cached reply is the reply bd's output gives.
pub(crate) fn finish_beads_action(
    action: &str,
    command: &ProcessCommand,
    output: CommandOutput,
) -> Result<Value, TypedOperationError> {
    if action == "show" && output.exit_code == 0 {
        let (issue, stdout) = parse_beads_show_output(&output.stdout)?;
        return Ok(json!({
            "action": action,
            "command": command_summary_json(&command.summary()),
            "exitCode": 0,
            "issue": issue,
            "stderr": output.stderr,
            "stdout": stdout,
        }));
    }
    if matches!(action, "board" | "listAllLabels") {
        if output.exit_code != 0 {
            let mut result = typed_result(action, command, output);
            if action == "board" {
                result
                    .as_object_mut()
                    .expect("typed result object")
                    .insert("issues".to_string(), Value::Array(Vec::new()));
            }
            return Ok(result);
        }
        let (issues, stdout) = parse_beads_board_output(&output.stdout)?;
        if action == "listAllLabels" {
            let labels_stdout = serde_json::to_string(&derive_beads_label_counts(&issues))
                .map_err(|_| {
                    TypedOperationError::bad_request("Could not serialize Beads label counts.")
                })?;
            return Ok(json!({
                "action": action,
                "command": command_summary_json(&command.summary()),
                "exitCode": 0,
                "stderr": output.stderr,
                "stdout": labels_stdout,
            }));
        }
        return Ok(json!({
            "action": action,
            "command": command_summary_json(&command.summary()),
            "exitCode": 0,
            "issues": issues,
            "stderr": output.stderr,
            "stdout": stdout,
        }));
    }
    Ok(typed_result(action, command, output))
}

fn build_beads_command(
    action: &str,
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<ProcessCommand, TypedOperationError> {
    let bd = require_system_bd().map_err(TypedOperationError::dependency_unavailable)?;
    build_beads_command_with_executable(action, params, context, &bd.executable_path)
}

pub(crate) fn build_beads_command_with_executable(
    action: &str,
    params: &Map<String, Value>,
    context: &TypedOperationContext,
    bd_executable_path: &str,
) -> Result<ProcessCommand, TypedOperationError> {
    let cwd = resolve_beads_cwd(context);
    Ok(match action {
        "board" | "list" => ProcessCommand::new(
            bd_executable_path,
            vec!["list", "--all", "-n", "0", "--json"],
            &cwd,
        ),
        "addLabel" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "label".to_string(),
                "add".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                normalize_required_text(params.get("label"), "label")?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "close" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "close".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "comment" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "comments".to_string(),
                "add".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                normalize_required_text(params.get("comment"), "comment")?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "configGet" => ProcessCommand::new(
            bd_executable_path,
            vec!["config", "get", "status.custom", "--json"],
            &cwd,
        ),
        "configGetIssuePrefix" => ProcessCommand::new(
            bd_executable_path,
            vec!["config", "get", "issue_prefix", "--json"],
            &cwd,
        ),
        "configSet" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "config".to_string(),
                "set".to_string(),
                "status.custom".to_string(),
                normalize_required_text(params.get("value"), "value")?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "renamePrefix" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "rename-prefix".to_string(),
                normalize_beads_rename_prefix(params.get("value"))?,
                "--repair".to_string(),
                "--json".to_string(),
            ],
            &cwd,
        ),
        "create" => ProcessCommand::new(
            bd_executable_path,
            super::beads_view_actions::build_beads_create_args(params)?,
            &cwd,
        ),
        "delete" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "delete".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                "--force".to_string(),
                "--json".to_string(),
            ],
            &cwd,
        ),
        "depAdd" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "dep".to_string(),
                "add".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                normalize_issue_id(params.get("dependsOnId"))?,
                "--type".to_string(),
                normalize_beads_dependency_type(params.get("depType"))?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "depRemove" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "dep".to_string(),
                "remove".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                normalize_issue_id(params.get("dependsOnId"))?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "listAllLabels" => {
            /*
            CDXC:ProjectBoard 2026-06-19-14:38:
            Beads label vocabulary requests must share the board list read path instead of calling `label list-all`, because the board list output already contains the labels needed by the UI and avoids the slower issue-by-issue inventory path.
            */
            ProcessCommand::new(
                bd_executable_path,
                vec!["list", "--all", "-n", "0", "--json"],
                &cwd,
            )
        }
        "removeLabel" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "label".to_string(),
                "remove".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                normalize_required_text(params.get("label"), "label")?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "search" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "search".to_string(),
                normalize_required_text(params.get("query"), "query")?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "setLabels" => {
            let mut args = vec![
                "update".to_string(),
                normalize_issue_id(params.get("issueId"))?,
            ];
            args.extend(build_beads_set_label_args(params.get("labels"))?);
            args.push("--json".to_string());
            ProcessCommand::new(bd_executable_path, args, &cwd)
        }
        "show" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "show".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                "--include-comments".to_string(),
                "--json".to_string(),
            ],
            &cwd,
        ),
        "status" => ProcessCommand::new(bd_executable_path, vec!["status"], &cwd),
        "update" => {
            let mut args = vec![
                "update".to_string(),
                normalize_issue_id(params.get("issueId"))?,
            ];
            args.extend(build_beads_update_args(params)?);
            args.push("--json".to_string());
            ProcessCommand::new(bd_executable_path, args, &cwd)
        }
        "updateDescription" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "update".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                "--description".to_string(),
                nullish_value_to_string(params.get("description"), ""),
                "--json".to_string(),
            ],
            &cwd,
        ),
        "updateEstimate" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "update".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                "--estimate".to_string(),
                normalize_beads_estimate(params.get("estimate"))?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "updatePriority" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "update".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                "--priority".to_string(),
                normalize_required_text(params.get("priority"), "priority")?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "updateStatus" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "update".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                "--status".to_string(),
                normalize_beads_status(params.get("status"))?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        "updateTitle" => ProcessCommand::new(
            bd_executable_path,
            vec![
                "update".to_string(),
                normalize_issue_id(params.get("issueId"))?,
                "--title".to_string(),
                normalize_required_text(params.get("title"), "title")?,
                "--json".to_string(),
            ],
            &cwd,
        ),
        other => {
            return super::beads_view_actions::build_beads_view_command(
                other,
                params,
                &cwd,
                bd_executable_path,
            )
        }
    })
}

/// What `bd where` says about a folder's Beads workspace.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BeadsWorkspace {
    /// The folder belongs to the workspace at this absolute `.beads` path.
    Workspace(String),
    /// bd found no workspace (`no_beads_directory`), or only the home folder's `~/.beads`.
    None,
    /// bd failed for another reason, timed out, or printed something unreadable.
    Failed(String),
}

/// CDXC:ProjectBoard 2026-11-10 WHY:
/// A `.beads` folder is not a Beads workspace: `~/.beads` holds only bd's machine id, and an empty folder or one with only `issues.jsonl` has no workspace either, while a worktree or a subfolder with no `.beads` of its own can belong to one through bd's walk-up and `.beads/redirect`. So bd decides, through `bd where --json`. The home folder's `~/.beads` never counts, because counting it made the commit check skip every pre-commit hook in repositories under the home folder.
#[crate::one_copy]
pub(crate) async fn resolve_beads_workspace(
    cwd: &str,
    bd_executable_path: &str,
    context: &TypedOperationContext,
) -> BeadsWorkspace {
    let command = ProcessCommand::new(bd_executable_path, vec!["where", "--json"], cwd);
    let output = match run_process_command(&command, context).await {
        Ok(output) => output,
        Err(error) => return BeadsWorkspace::Failed(error.message),
    };
    if output.exit_code != 0 {
        if beads_where_reports_no_workspace(&output.stdout)
            || beads_where_reports_no_workspace(&output.stderr)
        {
            return BeadsWorkspace::None;
        }
        return BeadsWorkspace::Failed(output.stderr.or_else("bd where failed."));
    }
    match normalize_beads_where_directory(&output.stdout) {
        Ok(path) if is_home_beads_directory(&path) => BeadsWorkspace::None,
        Ok(path) => BeadsWorkspace::Workspace(path),
        Err(error) => BeadsWorkspace::Failed(error.message),
    }
}

pub(crate) fn beads_where_reports_no_workspace(text: &str) -> bool {
    serde_json::from_str::<Value>(text.trim())
        .ok()
        .and_then(|parsed| {
            parsed
                .get("error")
                .and_then(Value::as_str)
                .map(|error| error == "no_beads_directory")
        })
        .unwrap_or(false)
}

pub(crate) fn is_home_beads_directory(beads_path: &str) -> bool {
    let home = ghostex_paths::user_home_dir();
    if !home.is_absolute() {
        return false;
    }
    match (
        fs::canonicalize(beads_path),
        fs::canonicalize(home.join(".beads")),
    ) {
        (Ok(beads), Ok(home_beads)) => beads == home_beads,
        _ => false,
    }
}

pub(crate) async fn ensure_beads_git_hooks(
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    let bd = require_system_bd().ok().map(|tool| tool.executable_path);
    ensure_beads_git_hooks_with_executable(context, bd.as_deref()).await
}

/// CDXC:ProjectBoard 2026-11-10 WHY:
/// Ghostex no longer writes Beads hooks: pointing the shared `core.hooksPath` at its own `ghostex-hooks` folder turned off the repository's own hooks in the main checkout and every worktree, and its hooks never ran the ones they replaced. Creating or opening a worktree now only repairs an old install, and when in doubt it keeps the path: it unsets `core.hooksPath` only when it points at Ghostex's folder, every file there is byte-identical to a template Ghostex once wrote, and bd says the repository uses no bd git hooks (no Beads workspace, no tracked JSONL file, or both `export.auto` and `import.auto` off). In every other case it keeps the path: when it established that the repository tracks a JSONL file it tells the user to unset the path and run `bd hooks install`, and when bd or git could not answer (bd missing, a failed read or probe, a timeout) it names that reason instead, because a failed check proves nothing and unsetting the path before `bd hooks install` works would leave the repository without the import hooks it needs. It never fails the worktree action for this (`exitCode` is non-zero only when git itself fails), and it never writes or deletes a file.
pub(crate) async fn ensure_beads_git_hooks_with_executable(
    context: &TypedOperationContext,
    bd_executable_path: Option<&str>,
) -> Result<Value, TypedOperationError> {
    let configured =
        run_hooks_git(context, &["config", "--local", "--get", "core.hooksPath"]).await?;
    if configured.exit_code == 1 {
        return Ok(beads_hooks_result(
            0,
            "skipped: no Ghostex hooks setting",
            "",
        ));
    }
    if configured.exit_code != 0 {
        return Ok(beads_hooks_git_failure(
            configured,
            "Could not read the Git hooks setting.",
        ));
    }
    let common_git_dir = run_hooks_git(context, &["rev-parse", "--git-common-dir"]).await?;
    if common_git_dir.exit_code != 0 || common_git_dir.stdout.trim().is_empty() {
        return Ok(beads_hooks_git_failure(
            common_git_dir,
            "Could not resolve Git common directory.",
        ));
    }
    let common_git_dir = resolve_path_against(&context.cwd, common_git_dir.stdout.trim());
    let ghostex_hooks = common_git_dir.join("ghostex-hooks");
    let configured_path = resolve_path_against(&context.cwd, configured.stdout.trim());
    if !same_directory_path(&configured_path, &ghostex_hooks) {
        return Ok(beads_hooks_result(
            0,
            "skipped: no Ghostex hooks setting",
            "",
        ));
    }
    let repo_root = beads_hooks_repo_root(&common_git_dir, &context.cwd);
    if !ghostex_beads_hooks_folder_is_unchanged(&ghostex_hooks) {
        return Ok(beads_hooks_result(
            0,
            "kept: changed by hand",
            &format!(
                "Ghostex left this repository's git hooks setting alone because its Beads hooks folder was edited. Check core.hooksPath in {repo_root}."
            ),
        ));
    }
    match repository_bd_hooks_use(context, bd_executable_path, &common_git_dir).await {
        BdHooksUse::NotUsed => {}
        BdHooksUse::TrackedJsonl(file) => {
            return Ok(beads_hooks_result(
                0,
                "needsBdHooksInstall",
                &format!(
                    "Ghostex kept its Beads git hooks because this repository keeps issues in a tracked JSONL file ({}). To use your own hooks again, run `git config --unset core.hooksPath`, then `bd hooks install`, in {repo_root}.",
                    file.display()
                ),
            ));
        }
        BdHooksUse::Unknown { result, reason } => {
            return Ok(beads_hooks_result(
                0,
                result,
                &format!(
                    "Ghostex kept its Beads git hooks setting because {reason}, so it could not tell whether this repository still needs them. Fix that first, then create or open a worktree again and Ghostex checks again ({repo_root})."
                ),
            ));
        }
    }
    let unset = run_hooks_git(context, &["config", "--local", "--unset", "core.hooksPath"]).await?;
    if unset.exit_code != 0 {
        return Ok(beads_hooks_git_failure(
            unset,
            "Could not reset the Git hooks setting.",
        ));
    }
    Ok(beads_hooks_result(
        0,
        "repaired: the repository's own git hooks run again",
        "",
    ))
}

/// Whether the repository still relies on bd's git hooks. Anything Ghostex could not establish is `Unknown`, which keeps the path.
enum BdHooksUse {
    /// No Beads workspace, both auto flags off, or no JSONL file tracked by this repository.
    NotUsed,
    /// This repository tracks this JSONL file and an auto flag is on.
    TrackedJsonl(PathBuf),
    /// `result` is the answer's `stdout` token; `reason` finishes "Ghostex kept its Beads git hooks setting because …".
    Unknown {
        result: &'static str,
        reason: String,
    },
}

#[crate::one_copy]
async fn repository_bd_hooks_use(
    context: &TypedOperationContext,
    bd: Option<&str>,
    common_git_dir: &Path,
) -> BdHooksUse {
    let bd_failed = |reason: String| BdHooksUse::Unknown {
        result: "kept: bd failed",
        reason,
    };
    let Some(bd) = bd else {
        return BdHooksUse::Unknown {
            result: "kept: bd not found",
            reason: "it could not find the bd command (install Beads or put bd on the PATH)"
                .to_string(),
        };
    };
    let workspace = match resolve_beads_workspace(&context.cwd, bd, context).await {
        BeadsWorkspace::Workspace(path) => path,
        BeadsWorkspace::None => return BdHooksUse::NotUsed,
        BeadsWorkspace::Failed(message) => {
            return bd_failed(format!("`bd where` failed: {}", one_line(&message)))
        }
    };
    let mut values = Vec::new();
    for key in ["export.auto", "import.auto", "export.path", "import.path"] {
        match read_beads_config_value(context, bd, key).await {
            Ok(value) => values.push(value),
            Err(message) => {
                return bd_failed(format!(
                    "it could not read bd's config (`bd config get {key}`: {})",
                    one_line(&message)
                ))
            }
        }
    }
    let mut flags = Vec::new();
    for (key, value, default) in [
        ("export.auto", &values[0], false),
        ("import.auto", &values[1], true),
    ] {
        match beads_config_flag(value, default) {
            Some(flag) => flags.push(flag),
            None => {
                return bd_failed(format!(
                    "bd's `{key}` setting has a value it does not understand ({value})"
                ))
            }
        }
    }
    if flags.iter().all(|flag| !flag) {
        return BdHooksUse::NotUsed;
    }
    let workspace = Path::new(&workspace);
    let mut candidates = vec![workspace.join("issues.jsonl")];
    for configured in [&values[2], &values[3]] {
        if !configured.is_empty() {
            candidates.push(workspace.join(configured));
        }
    }
    let files_unreadable = |error: std::io::Error| BdHooksUse::Unknown {
        result: "kept: files unreadable",
        reason: format!(
            "it could not list the Beads folder {}: {error}",
            workspace.display()
        ),
    };
    let entries = match fs::read_dir(workspace) {
        Ok(entries) => entries,
        Err(error) => return files_unreadable(error),
    };
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(error) => return files_unreadable(error),
        };
        if path
            .extension()
            .is_some_and(|extension| extension == "jsonl")
        {
            candidates.push(path);
        }
    }
    for candidate in candidates {
        match jsonl_tracked_by_repository(context, &candidate, common_git_dir).await {
            Ok(false) => {}
            Ok(true) => return BdHooksUse::TrackedJsonl(candidate),
            Err(message) => {
                return BdHooksUse::Unknown {
                    result: "kept: git check failed",
                    reason: format!(
                        "git could not tell whether {} is tracked: {}",
                        candidate.display(),
                        one_line(&message)
                    ),
                }
            }
        }
    }
    BdHooksUse::NotUsed
}

/// `Ok(false)` only when git says the file is not tracked by this repository (its folder is outside any repository, in another one, or git lists no such file); every other failure is `Err`.
async fn jsonl_tracked_by_repository(
    context: &TypedOperationContext,
    file: &Path,
    common_git_dir: &Path,
) -> Result<bool, String> {
    // A tracked file can be missing from the checkout, so ask from its nearest existing folder.
    let mut folder = file.parent().ok_or("it has no parent folder")?;
    loop {
        match fs::metadata(folder) {
            Ok(metadata) if metadata.is_dir() => break,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", folder.display())),
        }
        folder = folder.parent().ok_or("none of its folders exist")?;
    }
    let relative = file
        .strip_prefix(folder)
        .map_err(|_| "its path could not be resolved".to_string())?
        .to_string_lossy()
        .to_string();
    let folder_text = folder.to_string_lossy().to_string();
    let folder_common = run_tracked_probe(
        context,
        &folder_text,
        vec!["rev-parse".to_string(), "--git-common-dir".to_string()],
    )
    .await?;
    if folder_common.exit_code != 0 {
        if git_found_no_repository_above(folder, &folder_common.stderr)? {
            return Ok(false);
        }
        return Err(folder_common.stderr.or_else("git rev-parse failed"));
    }
    if !same_directory_path(
        &resolve_path_against(&folder_text, folder_common.stdout.trim()),
        common_git_dir,
    ) {
        return Ok(false);
    }
    let listed = run_tracked_probe(
        context,
        &folder_text,
        vec![
            "--literal-pathspecs".to_string(),
            "ls-files".to_string(),
            "--error-unmatch".to_string(),
            "--".to_string(),
            relative,
        ],
    )
    .await?;
    match listed.exit_code {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(listed.stderr.or_else("git ls-files failed")),
    }
}

/// True only for a folder outside any repository (a redirected workspace): git's discovery message, and no `.git` file or folder in the folder or any folder above it. A `.git` that git could not use (a stale `gitdir:` pointer prints "not a git repository: <path>") is broken repository metadata, not proof the file is outside this repository.
fn git_found_no_repository_above(folder: &Path, stderr: &str) -> Result<bool, String> {
    if !stderr.starts_with("fatal: not a git repository (or any") {
        return Ok(false);
    }
    for ancestor in folder.ancestors() {
        match fs::symlink_metadata(ancestor.join(".git")) {
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", ancestor.join(".git").display())),
        }
    }
    Ok(true)
}

/// A git probe whose start failure or timeout is an error, never an answer.
#[crate::one_copy]
async fn run_tracked_probe(
    context: &TypedOperationContext,
    cwd: &str,
    args: Vec<String>,
) -> Result<CommandOutput, String> {
    let output = run_process_command(&ProcessCommand::new("git", args, cwd), context)
        .await
        .map_err(|error| error.message)?;
    match &output.error {
        Some(error) => Err(error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("git did not answer")
            .to_string()),
        None => Ok(output),
    }
}

/// The `value` of `bd config get <key> --json`, or why it could not be read.
async fn read_beads_config_value(
    context: &TypedOperationContext,
    bd: &str,
    key: &str,
) -> Result<String, String> {
    let output = run_process_command(
        &ProcessCommand::new(bd, vec!["config", "get", key, "--json"], &context.cwd),
        context,
    )
    .await
    .map_err(|error| error.message)?;
    if let Some(error) = &output.error {
        return Err(error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("bd did not answer")
            .to_string());
    }
    if output.exit_code != 0 {
        return Err(output.stderr.or_else("bd exited with an error"));
    }
    let parsed: Value = serde_json::from_str(output.stdout.trim())
        .map_err(|_| "bd's answer was not JSON".to_string())?;
    if parsed.get("key").and_then(Value::as_str) != Some(key) {
        return Err("bd answered for another key".to_string());
    }
    parsed
        .get("value")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .ok_or_else(|| "bd's answer had no value".to_string())
}

/// The first line of a tool's message, for a one-line reason.
fn one_line(message: &str) -> &str {
    message.lines().next().unwrap_or("").trim()
}

/// An unset flag takes bd's default; a value bd's config parser might read differently counts as unknown.
fn beads_config_flag(value: &str, default: bool) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "" => Some(default),
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

async fn run_hooks_git(
    context: &TypedOperationContext,
    args: &[&str],
) -> Result<CommandOutput, TypedOperationError> {
    run_process_command(
        &ProcessCommand::new("git", args.to_vec(), &context.cwd),
        context,
    )
    .await
}

fn beads_hooks_result(exit_code: i32, stdout: &str, stderr: &str) -> Value {
    json!({
        "action": "ensureBeadsHooks",
        "exitCode": exit_code,
        "stderr": stderr,
        "stdout": stdout,
    })
}

fn beads_hooks_git_failure(output: CommandOutput, fallback: &str) -> Value {
    beads_hooks_result(
        if output.exit_code == 0 {
            1
        } else {
            output.exit_code
        },
        "",
        &output.stderr.or_else(fallback),
    )
}

/// The main checkout's folder for the messages: the parent of a `.git` common directory, else the worktree's own folder.
fn beads_hooks_repo_root(common_git_dir: &Path, cwd: &str) -> String {
    if common_git_dir
        .file_name()
        .is_some_and(|name| name == ".git")
    {
        if let Some(parent) = common_git_dir.parent() {
            return parent.to_string_lossy().to_string();
        }
    }
    cwd.to_string()
}

fn same_directory_path(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// True when the folder holds only Ghostex hook files, each byte-identical to a template Ghostex once wrote for its own header values. An empty folder, a link, an extra file or any changed byte means someone edited it.
fn ghostex_beads_hooks_folder_is_unchanged(folder: &Path) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    let mut hook_files = 0usize;
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if !BEADS_GIT_HOOK_NAMES.contains(&name.as_str()) {
            return false;
        }
        let path = entry.path();
        let is_file = fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file());
        let Some(text) = is_file
            .then(|| fs::read(&path).ok())
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok())
        else {
            return false;
        };
        let (Some(bd), Some(beads_path), Some(hook_name)) = (
            ghostex_beads_hook_header_value(&text, "BD_BIN="),
            ghostex_beads_hook_header_value(&text, "BEADS_DIR_VALUE="),
            ghostex_beads_hook_header_value(&text, "HOOK_NAME="),
        ) else {
            return false;
        };
        if hook_name != name
            || !ghostex_beads_hook_templates(&bd, &beads_path, &hook_name).contains(&text)
        {
            return false;
        }
        hook_files += 1;
    }
    hook_files > 0
}

/// The unquoted value of a `NAME='value'` header line, or `None` when it is missing or not quoted the way Ghostex quoted it.
fn ghostex_beads_hook_header_value(text: &str, prefix: &str) -> Option<String> {
    let quoted = text.lines().find_map(|line| line.strip_prefix(prefix))?;
    let value = quoted
        .strip_prefix('\'')?
        .strip_suffix('\'')?
        .replace("'\\''", "'");
    (shell_single_quote(&value) == quoted).then_some(value)
}

/// The exact bytes of every hook template Ghostex ever wrote, for one hook.
pub(crate) fn ghostex_beads_hook_templates(
    bd: &str,
    beads_path: &str,
    hook_name: &str,
) -> [String; 3] {
    let header = format!(
        "{GHOSTEX_BEADS_HOOK_PREAMBLE}BD_BIN={}\nBEADS_DIR_VALUE={}\nHOOK_NAME={}\n",
        shell_single_quote(bd),
        shell_single_quote(beads_path),
        shell_single_quote(hook_name),
    );
    [
        format!("{header}{GHOSTEX_BEADS_HOOK_BODY_TYPESCRIPT}"),
        format!("{header}{GHOSTEX_BEADS_HOOK_BODY_FIRST_RUST}"),
        build_ghostex_beads_git_hook_script(hook_name, bd, beads_path),
    ]
}

const GHOSTEX_BEADS_HOOK_PREAMBLE: &str = "#!/usr/bin/env sh\n# Ghostex-managed Beads hook. This local file is generated under the common Git directory.\n";

/// The body (after the three header lines) of the hooks the TypeScript gxserver wrote (June 2026).
const GHOSTEX_BEADS_HOOK_BODY_TYPESCRIPT: &str = r#"if [ ! -x "$BD_BIN" ]; then
  echo "Warning: Ghostex bundled bd is missing; skipping Beads hook" >&2
  exit 0
fi
export BEADS_DIR="$BEADS_DIR_VALUE"
export BD_GIT_HOOK=1
export PATH="$(dirname "$BD_BIN"):$PATH"
run_bd_hook() {
  _bd_timeout=${BEADS_HOOK_TIMEOUT:-300}
  _bd_used_perl=0
  if command -v timeout >/dev/null 2>&1; then
    timeout "$_bd_timeout" "$BD_BIN" hooks run "$HOOK_NAME" "$@"
    _bd_exit=$?
  elif command -v gtimeout >/dev/null 2>&1; then
    gtimeout "$_bd_timeout" "$BD_BIN" hooks run "$HOOK_NAME" "$@"
    _bd_exit=$?
  elif command -v perl >/dev/null 2>&1; then
    _bd_used_perl=1
    perl -e 'alarm shift; exec @ARGV' "$_bd_timeout" "$BD_BIN" hooks run "$HOOK_NAME" "$@"
    _bd_exit=$?
  else
    echo >&2 "beads: hook '$HOOK_NAME' running without timeout; install coreutils or perl to enable BEADS_HOOK_TIMEOUT"
    "$BD_BIN" hooks run "$HOOK_NAME" "$@"
    _bd_exit=$?
  fi
  if [ $_bd_exit -eq 124 ] || { [ $_bd_used_perl -eq 1 ] && [ $_bd_exit -eq 142 ]; }; then
    echo >&2 "beads: hook '$HOOK_NAME' timed out after ${_bd_timeout}s; continuing without beads"
    _bd_exit=0
  fi
  if [ $_bd_exit -eq 3 ]; then
    echo >&2 "beads: database not initialized; skipping hook '$HOOK_NAME'"
    _bd_exit=0
  fi
  return $_bd_exit
}
run_bd_hook "$@"
exit $?
"#;

/// The body of the hooks the first Rust gxserver wrote (June to August 2026), before its missing-bd warning was reworded.
const GHOSTEX_BEADS_HOOK_BODY_FIRST_RUST: &str = r#"if [ ! -x "$BD_BIN" ]; then
echo "Warning: Ghostex bundled bd is missing; skipping Beads hook" >&2
exit 0
fi
export BEADS_DIR="$BEADS_DIR_VALUE"
export BD_GIT_HOOK=1
export PATH="$(dirname "$BD_BIN"):$PATH"
run_bd_hook() {
_bd_timeout=${BEADS_HOOK_TIMEOUT:-300}
_bd_used_perl=0
if command -v timeout >/dev/null 2>&1; then
timeout "$_bd_timeout" "$BD_BIN" hooks run "$HOOK_NAME" "$@"
_bd_exit=$?
elif command -v gtimeout >/dev/null 2>&1; then
gtimeout "$_bd_timeout" "$BD_BIN" hooks run "$HOOK_NAME" "$@"
_bd_exit=$?
elif command -v perl >/dev/null 2>&1; then
_bd_used_perl=1
perl -e 'alarm shift; exec @ARGV' "$_bd_timeout" "$BD_BIN" hooks run "$HOOK_NAME" "$@"
_bd_exit=$?
else
echo >&2 "beads: hook '$HOOK_NAME' running without timeout; install coreutils or perl to enable BEADS_HOOK_TIMEOUT"
"$BD_BIN" hooks run "$HOOK_NAME" "$@"
_bd_exit=$?
fi
if [ $_bd_exit -eq 124 ] || { [ $_bd_used_perl -eq 1 ] && [ $_bd_exit -eq 142 ]; }; then
echo >&2 "beads: hook '$HOOK_NAME' timed out after ${_bd_timeout}s; continuing without beads"
_bd_exit=0
fi
if [ $_bd_exit -eq 3 ]; then
echo >&2 "beads: database not initialized; skipping hook '$HOOK_NAME'"
_bd_exit=0
fi
return $_bd_exit
}
run_bd_hook "$@"
exit $?
"#;

pub(crate) fn normalize_beads_where_directory(stdout: &str) -> Result<String, TypedOperationError> {
    let parsed: Value = serde_json::from_str(stdout.trim())
        .map_err(|_| TypedOperationError::bad_request("Beads where output was not valid JSON."))?;
    let beads_path = parsed.get("path").and_then(Value::as_str).unwrap_or("");
    if !Path::new(beads_path).is_absolute() {
        return Err(TypedOperationError::bad_request(
            "Beads where output did not include an absolute storage path.",
        ));
    }
    let metadata = fs::metadata(beads_path)
        .map_err(|_| TypedOperationError::bad_request("Beads storage path is not a directory."))?;
    if !metadata.is_dir() {
        return Err(TypedOperationError::bad_request(
            "Beads storage path is not a directory.",
        ));
    }
    Ok(beads_path.to_string())
}

pub(crate) fn build_ghostex_beads_git_hook_script(
    hook_name: &str,
    bd: &str,
    beads_path: &str,
) -> String {
    format!(
        "#!/usr/bin/env sh\n\
# Ghostex-managed Beads hook. This local file is generated under the common Git directory.\n\
BD_BIN={}\n\
BEADS_DIR_VALUE={}\n\
HOOK_NAME={}\n\
if [ ! -x \"$BD_BIN\" ]; then\n\
  echo \"Warning: the configured bd executable is missing; install or update Beads, then reinstall hooks\" >&2\n\
  exit 0\n\
fi\n\
export BEADS_DIR=\"$BEADS_DIR_VALUE\"\n\
export BD_GIT_HOOK=1\n\
export PATH=\"$(dirname \"$BD_BIN\"):$PATH\"\n\
run_bd_hook() {{\n\
  _bd_timeout=${{BEADS_HOOK_TIMEOUT:-300}}\n\
  _bd_used_perl=0\n\
  if command -v timeout >/dev/null 2>&1; then\n\
    timeout \"$_bd_timeout\" \"$BD_BIN\" hooks run \"$HOOK_NAME\" \"$@\"\n\
    _bd_exit=$?\n\
  elif command -v gtimeout >/dev/null 2>&1; then\n\
    gtimeout \"$_bd_timeout\" \"$BD_BIN\" hooks run \"$HOOK_NAME\" \"$@\"\n\
    _bd_exit=$?\n\
  elif command -v perl >/dev/null 2>&1; then\n\
    _bd_used_perl=1\n\
    perl -e 'alarm shift; exec @ARGV' \"$_bd_timeout\" \"$BD_BIN\" hooks run \"$HOOK_NAME\" \"$@\"\n\
    _bd_exit=$?\n\
  else\n\
    echo >&2 \"beads: hook '$HOOK_NAME' running without timeout; install coreutils or perl to enable BEADS_HOOK_TIMEOUT\"\n\
    \"$BD_BIN\" hooks run \"$HOOK_NAME\" \"$@\"\n\
    _bd_exit=$?\n\
  fi\n\
  if [ $_bd_exit -eq 124 ] || {{ [ $_bd_used_perl -eq 1 ] && [ $_bd_exit -eq 142 ]; }}; then\n\
    echo >&2 \"beads: hook '$HOOK_NAME' timed out after ${{_bd_timeout}}s; continuing without beads\"\n\
    _bd_exit=0\n\
  fi\n\
  if [ $_bd_exit -eq 3 ]; then\n\
    echo >&2 \"beads: database not initialized; skipping hook '$HOOK_NAME'\"\n\
    _bd_exit=0\n\
  fi\n\
  return $_bd_exit\n\
}}\n\
run_bd_hook \"$@\"\n\
exit $?\n",
        shell_single_quote(bd),
        shell_single_quote(beads_path),
        shell_single_quote(hook_name),
    )
}

pub(crate) fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn normalize_beads_action(input: Option<&Value>) -> Result<String, TypedOperationError> {
    let action = input.and_then(Value::as_str).unwrap_or("undefined");
    match action {
        "addLabel"
        | "board"
        | "close"
        | "comment"
        | "configGet"
        | "configGetIssuePrefix"
        | "configSet"
        | "create"
        | "delete"
        | "depAdd"
        | "depRemove"
        | "list"
        | "listAllLabels"
        | "renamePrefix"
        | "removeLabel"
        | "search"
        | "setLabels"
        | "show"
        | "status"
        | "storageExists"
        | "update"
        | "updateDescription"
        | "updateEstimate"
        | "updatePriority"
        | "updateStatus"
        | "updateTitle" => Ok(action.to_string()),
        other if super::beads_view_actions::is_beads_view_action(other) => Ok(other.to_string()),
        _ => Err(TypedOperationError::bad_request(format!(
            "Unsupported Beads action: {}",
            display_unknown_value(input)
        ))),
    }
}

/*
CDXC:ProjectBoard 2026-08-21:
Beads owns the set of valid statuses: a board can define its own through
`bd config set status.custom`, so a fixed list here was rejecting real statuses
before bd ever saw them and made custom board columns undraggable. Validate the
shape only and let bd be the authority on which statuses exist — it already
returns a clear error for a name it does not know, and args are passed to the
process without a shell, so this is a well-formedness check, not a safety gate.
*/
pub(crate) fn normalize_beads_status(input: Option<&Value>) -> Result<String, TypedOperationError> {
    let status = normalize_required_text(input, "status")?;
    if status.len() <= 64
        && status.chars().enumerate().all(|(index, ch)| {
            (index == 0 && ch.is_ascii_alphabetic())
                || (index > 0 && (ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')))
        })
    {
        Ok(status)
    } else {
        Err(TypedOperationError::bad_request(format!(
            "Unsupported Beads status: {status}"
        )))
    }
}

fn normalize_beads_rename_prefix(input: Option<&Value>) -> Result<String, TypedOperationError> {
    let value = normalize_required_text(input, "value")?.to_ascii_lowercase();
    let mut normalized = String::new();
    for ch in value.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' {
            normalized.push(ch);
        } else if !normalized.ends_with('-') {
            normalized.push('-');
        }
    }
    let trimmed = normalized.trim_matches('-').to_string();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase())
    {
        return Err(TypedOperationError::bad_request(
            "value must start with a letter after normalization.",
        ));
    }
    Ok(format!("{trimmed}-"))
}

pub(crate) fn normalize_beads_estimate(
    input: Option<&Value>,
) -> Result<String, TypedOperationError> {
    let Some(number) = input.and_then(Value::as_i64) else {
        return Err(TypedOperationError::bad_request(
            "estimate must be a non-negative integer.",
        ));
    };
    if number < 0 {
        return Err(TypedOperationError::bad_request(
            "estimate must be a non-negative integer.",
        ));
    }
    Ok(number.to_string())
}

pub(crate) fn normalize_beads_dependency_type(
    input: Option<&Value>,
) -> Result<String, TypedOperationError> {
    let dep_type = input
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("blocks");
    if dep_type.len() <= 32
        && dep_type
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
    {
        Ok(dep_type.to_string())
    } else {
        Err(TypedOperationError::bad_request(
            "depType contains unsupported characters.",
        ))
    }
}

fn build_beads_update_args(
    params: &Map<String, Value>,
) -> Result<Vec<String>, TypedOperationError> {
    let mut args = Vec::new();
    if params.contains_key("status") {
        args.extend([
            "--status".to_string(),
            normalize_beads_status(params.get("status"))?,
        ]);
    }
    if params.contains_key("title") {
        args.extend([
            "--title".to_string(),
            normalize_required_text(params.get("title"), "title")?,
        ]);
    }
    if params.contains_key("description") {
        args.extend([
            "--description".to_string(),
            params
                .get("description")
                .map(value_to_string)
                .unwrap_or_default(),
        ]);
    }
    if params.contains_key("priority") {
        args.extend([
            "--priority".to_string(),
            normalize_required_text(params.get("priority"), "priority")?,
        ]);
    }
    if params.contains_key("estimate") {
        args.extend([
            "--estimate".to_string(),
            normalize_beads_estimate(params.get("estimate"))?,
        ]);
    }
    if params.contains_key("labels") {
        args.extend(build_beads_set_label_args(params.get("labels"))?);
    }
    // The Beads view's Links row (`capability::LINKS`); an empty value clears the link.
    for (key, flag) in [("externalRef", "--external-ref"), ("specId", "--spec-id")] {
        if params.contains_key(key) {
            args.push(format!(
                "{flag}={}",
                normalize_beads_link(params.get(key), key)?
            ));
        }
    }
    if args.is_empty() {
        return Err(TypedOperationError::bad_request(
            "Beads update requires at least one typed field.",
        ));
    }
    Ok(args)
}

/// A bead's external link or spec link: one line of text, empty to clear it.
fn normalize_beads_link(input: Option<&Value>, key: &str) -> Result<String, TypedOperationError> {
    let link = match input {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(link)) => link.trim().to_string(),
        Some(_) => {
            return Err(TypedOperationError::bad_request(format!(
                "{key} must be a string."
            )))
        }
    };
    if link.len() > 2_000 || link.contains('\n') || link.contains('\r') {
        return Err(TypedOperationError::bad_request(format!(
            "{key} must be one line of at most 2000 characters."
        )));
    }
    Ok(link)
}

fn build_beads_set_label_args(input: Option<&Value>) -> Result<Vec<String>, TypedOperationError> {
    let labels = match input {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(labels)) => labels.clone(),
        Some(_) => {
            return Err(TypedOperationError::bad_request(
                "labels must be an array of non-empty strings.",
            ))
        }
    };
    let mut args = Vec::new();
    for label in labels {
        args.extend([
            "--set-labels".to_string(),
            normalize_required_text(Some(&label), "label")?,
        ]);
    }
    Ok(args)
}

pub(crate) fn resolve_beads_cwd(context: &TypedOperationContext) -> String {
    context
        .beads_cwd
        .clone()
        .unwrap_or_else(|| context.cwd.clone())
}

pub(crate) fn parse_beads_board_output(
    stdout: &str,
) -> Result<(Vec<Value>, String), TypedOperationError> {
    parse_beads_board_output_with_limits(stdout, default_beads_board_limits())
}

pub(crate) fn parse_beads_show_output(
    stdout: &str,
) -> Result<(Value, String), TypedOperationError> {
    let parsed: Value = serde_json::from_str(stdout.trim()).map_err(|_| {
        TypedOperationError::bad_request("Beads issue detail output was not valid JSON.")
    })?;
    let payload = if let Some(data) = parsed.get("data") {
        data
    } else {
        &parsed
    };
    let issue = match payload {
        Value::Array(items) => {
            if items.len() != 1 {
                return Err(TypedOperationError::bad_request(
                    "Beads issue detail output must contain exactly one issue object.",
                ));
            }
            let issue = items[0].clone();
            if !issue.is_object() {
                return Err(TypedOperationError::bad_request(
                    "Beads issue detail output must contain exactly one issue object.",
                ));
            }
            issue
        }
        Value::Object(_) => payload.clone(),
        _ => {
            return Err(TypedOperationError::bad_request(
                "Beads issue detail output must contain exactly one issue object.",
            ))
        }
    };
    let stdout = serde_json::to_string(&issue)
        .map_err(|_| TypedOperationError::bad_request("Could not serialize Beads issue detail."))?;
    Ok((issue, stdout))
}

fn default_beads_board_limits() -> BeadsBoardLimits {
    BeadsBoardLimits {
        response_limit_bytes: BEADS_BOARD_RESPONSE_LIMIT_BYTES,
        row_limit: BEADS_BOARD_ROW_LIMIT,
    }
}

pub(crate) fn parse_beads_board_output_with_limits(
    stdout: &str,
    limits: BeadsBoardLimits,
) -> Result<(Vec<Value>, String), TypedOperationError> {
    let parsed: Value = serde_json::from_str(if stdout.trim().is_empty() {
        "[]"
    } else {
        stdout.trim()
    })
    .map_err(|_| TypedOperationError::bad_request("Beads board output was not valid JSON."))?;
    let payload = parsed
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| parsed.as_array().cloned())
        .ok_or_else(|| {
            TypedOperationError::bad_request("Beads board output must be a JSON array.")
        })?;
    let mut issues = Vec::new();
    let mut serialized = Vec::new();
    let mut response_bytes = 2usize;
    let mut row_count = 0usize;
    for item in payload {
        if !item.is_object() {
            continue;
        }
        row_count += 1;
        if row_count > limits.row_limit {
            return Err(TypedOperationError::bad_request(format!(
                "Beads board state exceeds the {}-row limit; refusing to return oversized board data.",
                limits.row_limit
            ))
            .with_details(json!({
                "rowCount": row_count,
                "rowLimit": limits.row_limit,
            })));
        }
        let text = serde_json::to_string(&item).unwrap_or_else(|_| "{}".to_string());
        let next_response_bytes =
            response_bytes + text.len() + if serialized.is_empty() { 0 } else { 1 };
        if next_response_bytes > limits.response_limit_bytes {
            return Err(TypedOperationError::bad_request(format!(
                "Beads board response exceeds the {}-byte serialized JSON limit; refusing to return oversized board data.",
                limits.response_limit_bytes
            ))
            .with_details(json!({
                "capturedBytes": response_bytes,
                "responseLimitBytes": limits.response_limit_bytes,
                "rowCount": row_count,
            })));
        }
        response_bytes = next_response_bytes;
        issues.push(item);
        serialized.push(text);
    }
    Ok((issues, format!("[{}]", serialized.join(","))))
}

pub(crate) fn derive_beads_label_counts(issues: &[Value]) -> Vec<BeadsLabelCount> {
    let mut counts = HashMap::<String, usize>::new();
    for issue in issues {
        let labels = issue
            .get("labels")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for label in labels {
            let normalized = label.as_str().map(str::trim).unwrap_or("");
            if normalized.is_empty() {
                continue;
            }
            *counts.entry(normalized.to_string()).or_insert(0) += 1;
        }
    }
    let mut labels = counts
        .into_iter()
        .map(|(label, count)| BeadsLabelCount { count, label })
        .collect::<Vec<_>>();
    labels.sort_by(|left, right| compare_beads_label_locale_order(&left.label, &right.label));
    labels
}

fn compare_beads_label_locale_order(left: &str, right: &str) -> Ordering {
    /*
    CDXC:ProjectBoard 2026-06-19-14:44:
    TypeScript sorts derived Beads labels with `localeCompare`. Keep Rust's common ASCII label ordering aligned without adding an ICU dependency to this typed-operation path; uncommon Unicode labels still fall back to deterministic string ordering after the ASCII-compatible pass.
    */
    let primary = compare_label_primary_order(left, right);
    if primary != Ordering::Equal {
        return primary;
    }
    compare_label_case_order(left, right).then_with(|| left.cmp(right))
}

fn compare_label_primary_order(left: &str, right: &str) -> Ordering {
    let mut left_chars = left.chars();
    let mut right_chars = right.chars();
    loop {
        match (left_chars.next(), right_chars.next()) {
            (Some(left_char), Some(right_char)) => {
                let ordering =
                    label_char_primary_key(left_char).cmp(&label_char_primary_key(right_char));
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn label_char_primary_key(ch: char) -> (u8, char) {
    match ch {
        '_' => (0, '\0'),
        '-' => (1, '\0'),
        ':' => (2, '\0'),
        '.' => (3, '\0'),
        '/' => (4, '\0'),
        ch if ch.is_ascii_digit() => (5, ch),
        ch if ch.is_ascii_alphabetic() => (6, ch.to_ascii_lowercase()),
        ch => (7, ch.to_lowercase().next().unwrap_or(ch)),
    }
}

fn compare_label_case_order(left: &str, right: &str) -> Ordering {
    let mut left_chars = left.chars();
    let mut right_chars = right.chars();
    loop {
        match (left_chars.next(), right_chars.next()) {
            (Some(left_char), Some(right_char)) => {
                let ordering = label_char_case_key(left_char).cmp(&label_char_case_key(right_char));
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn label_char_case_key(ch: char) -> u8 {
    if ch.is_uppercase() {
        1
    } else {
        0
    }
}
