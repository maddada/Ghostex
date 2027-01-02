use std::fs;
use std::io::Read;
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::platform::shell::command_shell;

use super::values::{
    expand_user_path, is_path_inside, json_value_to_javascript_string, normalize_path_string,
    run_process_command, typed_result, CommandSummary, ProcessCommand, TypedOperationContext,
    TypedOperationError, SETUP_COMMAND_LIMIT_BYTES,
};

#[crate::one_copy]
pub(crate) async fn run_project_setup_command(
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    let action = params.get("action").and_then(Value::as_str);
    if !matches!(
        action,
        Some("worktreeSetupCommand" | "worktreeCleanupCommand")
    ) {
        return Err(TypedOperationError::bad_request(format!(
            "Unsupported project setup action: {}",
            setup_action_value_to_string(params.get("action"))
        )));
    }
    let action = action.expect("validated setup action");
    let setup_project = resolve_project_setup_command_project(params, context)?;
    let worktree = Path::new(&context.cwd);
    let (commands, env) = if action == "worktreeCleanupCommand" {
        // Only a trusted project file has a cleanup command (Conductor's archive script); Ghostex's
        // own settings have none.
        match crate::project_file::project_root(Some(&setup_project))
            .filter(|root| crate::project_file::is_trusted(root))
            .and_then(|root| {
                crate::project_file::read_project_file(Some(worktree), &root)
                    .map(|file| (file, root))
            }) {
            Some((file, root)) => {
                let env = crate::project_file::script_environment(file.kind, &root, worktree);
                (file.cleanup, env)
            }
            None => (Vec::new(), Vec::new()),
        }
    } else {
        /*
        CDXC:Projects 2026-08-02:
        A project without its own worktree command now runs the Global Default. With
        no global configured this resolves to None and the operation still no-ops
        below, which is the pre-feature behavior.
        */
        // A trusted project file comes between the two (CDXC:Worktrees 2026-12-03 in
        // server/src/project_file.rs).
        match crate::project_file::resolve_worktree_setup(Some(&setup_project), Some(worktree)) {
            None => (Vec::new(), Vec::new()),
            Some(crate::project_file::WorktreeSetup::Command(text)) => (vec![text], Vec::new()),
            Some(crate::project_file::WorktreeSetup::File { file, root }) => {
                let env = crate::project_file::script_environment(file.kind, &root, worktree);
                (file.setup, env)
            }
        }
    };
    // The new chat's setup card shows the setup commands' last lines as they are printed
    // (worktree_setup_progress.rs); a cleanup command has no card.
    let progress_folder = (action == "worktreeSetupCommand").then(|| context.cwd.clone());
    if let Some(folder) = &progress_folder {
        crate::worktree_setup_progress::begin(folder);
    }
    let mut last = None;
    let ran = async {
        for command_text in commands {
            let command_text = normalize_project_setup_command(Some(&Value::String(command_text)))?;
            if command_text.is_empty() {
                continue;
            }
            let shell = command_shell();
            let command = ProcessCommand {
                args: vec![shell.command_flag(false).to_string(), command_text],
                cwd: context.cwd.clone(),
                env: env.clone(),
                executable: shell.executable.clone(),
                preserve_stdout_whitespace: false,
                result_command: Some(CommandSummary {
                    args: vec![
                        shell.command_flag(false).to_string(),
                        if action == "worktreeCleanupCommand" {
                            "<worktree cleanup command>"
                        } else {
                            "<worktree setup command>"
                        }
                        .to_string(),
                    ],
                    cwd: context.cwd.clone(),
                    executable: shell.executable.clone(),
                }),
                stdin: None,
            };
            let output = match &progress_folder {
                Some(folder) => {
                    let sink_folder = folder.clone();
                    super::live_output::run_process_command_with_live_output(
                        &command,
                        context,
                        std::sync::Arc::new(move |line: &str| {
                            crate::worktree_setup_progress::push_line(&sink_folder, line)
                        }),
                    )
                    .await?
                }
                None => run_process_command(&command, context).await?,
            };
            let failed = output.exit_code != 0;
            last = Some(typed_result(action, &command, output));
            // One after another, as Cursor runs a file's list; the first that fails stops the rest.
            if failed {
                break;
            }
        }
        Ok::<(), TypedOperationError>(())
    }
    .await;
    if let Some(folder) = &progress_folder {
        crate::worktree_setup_progress::end(folder);
    }
    ran?;
    Ok(last.unwrap_or_else(|| {
        json!({
            "action": action,
            "exitCode": 0,
            "stderr": "",
            "stdout": "",
        })
    }))
}

fn normalize_project_setup_command(input: Option<&Value>) -> Result<String, TypedOperationError> {
    let Some(text) = input.and_then(Value::as_str) else {
        return Ok(String::new());
    };
    if text.len() > SETUP_COMMAND_LIMIT_BYTES {
        return Err(TypedOperationError::bad_request(
            "worktreeCommand exceeds the 16384-byte limit.",
        ));
    }
    Ok(text.trim().to_string())
}

fn resolve_project_setup_command_project(
    params: &Map<String, Value>,
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    if let Some(project_id) = params
        .get("setupCommandProjectId")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        return context
            .projects
            .iter()
            .find(|candidate| {
                candidate.get("projectId").and_then(Value::as_str) == Some(project_id)
            })
            .cloned()
            .ok_or_else(|| {
                TypedOperationError::not_found(format!("Project {project_id} does not exist."))
            });
    }
    if let Some(path) = params
        .get("setupCommandProjectPath")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        let setup_path =
            normalize_project_setup_existing_directory_path(path, "setupCommandProjectPath")?;
        for candidate in &context.projects {
            if let Some(candidate_path) = candidate.get("path").and_then(Value::as_str) {
                if normalize_project_setup_existing_directory_path(candidate_path, "project.path")?
                    == setup_path
                {
                    return Ok(candidate.clone());
                }
            }
        }
        return Err(TypedOperationError::forbidden(
            "setupCommandProjectPath must be a registered gxserver project path.",
        ));
    }
    resolve_project_setup_command_for_context_cwd(context)
}

fn resolve_project_setup_command_for_context_cwd(
    context: &TypedOperationContext,
) -> Result<Value, TypedOperationError> {
    let context_cwd =
        normalize_project_setup_existing_directory_path(&context.cwd, "project.path")?;
    for candidate in &context.projects {
        if let Some(candidate_path) = candidate.get("path").and_then(Value::as_str) {
            if normalize_project_setup_existing_directory_path(candidate_path, "project.path")?
                == context_cwd
            {
                return Ok(candidate.clone());
            }
        }
    }
    Err(TypedOperationError::forbidden(
        "Project setup command target must be a registered gxserver project.",
    ))
}

fn normalize_project_setup_existing_directory_path(
    input: &str,
    field: &str,
) -> Result<String, TypedOperationError> {
    let path = normalize_project_setup_absolute_path(input, field)?;
    let metadata = fs::metadata(&path)
        .map_err(|_| TypedOperationError::not_found(format!("{field} does not exist: {path}")))?;
    if !metadata.is_dir() {
        return Err(TypedOperationError::bad_request(format!(
            "{field} is not a directory."
        )));
    }
    Ok(path)
}

fn normalize_project_setup_absolute_path(
    input: &str,
    field: &str,
) -> Result<String, TypedOperationError> {
    let text = input.trim();
    if text.is_empty() {
        return Err(TypedOperationError::bad_request(format!(
            "{field} must be a non-empty absolute path or ~/ path."
        )));
    }
    let expanded = expand_user_path(text);
    if !expanded.is_absolute() {
        return Err(TypedOperationError::bad_request(format!(
            "{field} must be absolute or start with ~/."
        )));
    }
    Ok(normalize_path_string(expanded))
}

fn setup_action_value_to_string(input: Option<&Value>) -> String {
    match input {
        None => "undefined".to_string(),
        Some(value) => json_value_to_javascript_string(value),
    }
}

/// The lines of `file_paths` together, and how many of them were counted.
pub(crate) fn count_project_file_lines(
    cwd: &str,
    file_paths: &[String],
) -> Result<(usize, usize), TypedOperationError> {
    let mut total = 0;
    // The files whose lines were read; the ones left out below are not counted.
    let mut counted = 0;
    // Each file is counted a chunk at a time, so a large one is never held in memory whole.
    let mut buffer = vec![0u8; 64 * 1024];
    for file_path in file_paths {
        let absolute = Path::new(cwd).join(file_path);
        if !is_path_inside(cwd, &absolute.to_string_lossy()) {
            return Err(TypedOperationError::forbidden(
                "filePath must stay inside the project.",
            ));
        }
        // Only a regular file has lines: a folder or a link to one failed the whole count ("Is a
        // directory"), and a dangling link or a file deleted since it was listed ("No such file").
        if !fs::metadata(&absolute).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        // A file that cannot be opened or read (gone since the listing, no permission, locked
        // on Windows) is left out rather than failing the whole count.
        let Ok(mut file) = fs::File::open(&absolute) else {
            continue;
        };
        let mut lines = 0;
        let mut readable = true;
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => lines += buffer[..read].iter().filter(|byte| **byte == b'\n').count(),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    readable = false;
                    break;
                }
            }
        }
        if readable {
            total += lines;
            counted += 1;
        }
    }
    Ok((total, counted))
}
