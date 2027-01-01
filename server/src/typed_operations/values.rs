use std::{
    env, fmt, fs,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::platform::process::NoConsoleWindow;
use serde_json::{json, Map, Value};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

pub(super) const TYPED_OPERATION_TIMEOUT_MS: u64 = 120_000;
pub(super) const TYPED_OPERATION_STDOUT_LIMIT_BYTES: usize = 4 * 1024 * 1024;
pub(super) const TYPED_OPERATION_STDERR_LIMIT_BYTES: usize = 4 * 1024 * 1024;
const COMMIT_MESSAGE_LIMIT_BYTES: usize = 64 * 1024;
pub(crate) const SETUP_COMMAND_LIMIT_BYTES: usize = 16 * 1024;
const FILE_PATH_LIMIT: usize = 500;

#[derive(Debug, Clone)]
pub struct TypedOperationError {
    pub code: &'static str,
    pub details: Option<Value>,
    pub message: String,
    pub scope_rejection: bool,
}

impl TypedOperationError {
    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self {
            code: "badRequest",
            details: None,
            message: message.into(),
            scope_rejection: false,
        }
    }

    pub(crate) fn dependency_unavailable(message: impl Into<String>) -> Self {
        Self {
            code: "dependencyUnavailable",
            details: None,
            message: message.into(),
            scope_rejection: false,
        }
    }

    /// The program (`git`, `gh`) is not installed on this computer. Still a dependency error for an action the user
    /// asked for; a background read uses `is_command_not_found` to answer "not available" instead of failing.
    pub(crate) fn command_not_found(executable: &str) -> Self {
        Self::dependency_unavailable(format!("{executable} is not installed on this computer."))
            .with_details(json!({ "reason": "commandNotFound", "executable": executable }))
    }

    pub(crate) fn is_command_not_found(&self) -> bool {
        self.details
            .as_ref()
            .and_then(|details| details.get("reason"))
            .and_then(Value::as_str)
            == Some("commandNotFound")
    }

    pub(crate) fn forbidden(message: impl Into<String>) -> Self {
        Self {
            code: "forbidden",
            details: None,
            message: message.into(),
            scope_rejection: false,
        }
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: "notFound",
            details: None,
            message: message.into(),
            scope_rejection: false,
        }
    }

    pub(crate) fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    pub(crate) fn with_scope_rejection(mut self) -> Self {
        self.scope_rejection = true;
        self
    }
}

impl fmt::Display for TypedOperationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message.fmt(formatter)
    }
}

impl std::error::Error for TypedOperationError {}

#[derive(Clone, Debug)]
pub struct TypedOperationContext {
    pub(crate) beads_cwd: Option<String>,
    pub(crate) cwd: String,
    pub(crate) env_path: Option<String>,
    pub(crate) projects: Vec<Value>,
}

#[derive(Clone, Debug)]
pub(crate) struct ProcessCommand {
    pub(crate) args: Vec<String>,
    pub(crate) cwd: String,
    pub(crate) env: Vec<(String, String)>,
    pub(crate) executable: String,
    pub(crate) preserve_stdout_whitespace: bool,
    pub(crate) result_command: Option<CommandSummary>,
    pub(crate) stdin: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CommandSummary {
    pub(crate) args: Vec<String>,
    pub(crate) cwd: String,
    pub(crate) executable: String,
}

#[derive(Clone, Debug)]
pub(crate) struct CommandOutput {
    pub(crate) error: Option<Value>,
    pub(crate) exit_code: i32,
    pub(crate) stderr: String,
    pub(crate) stdout: String,
}

impl ProcessCommand {
    pub(crate) fn new<S, A, C>(executable: S, args: Vec<A>, cwd: C) -> Self
    where
        S: Into<String>,
        A: Into<String>,
        C: Into<String>,
    {
        Self {
            args: args.into_iter().map(Into::into).collect(),
            cwd: cwd.into(),
            env: Vec::new(),
            executable: executable.into(),
            preserve_stdout_whitespace: false,
            result_command: None,
            stdin: None,
        }
    }

    pub(crate) fn with_result_args(mut self, args: Vec<&str>) -> Self {
        self.result_command = Some(CommandSummary {
            args: args.into_iter().map(str::to_string).collect(),
            cwd: self.cwd.clone(),
            executable: self.executable.clone(),
        });
        self
    }

    pub(crate) fn with_result_command(mut self, result_command: Option<CommandSummary>) -> Self {
        self.result_command = result_command;
        self
    }

    pub(crate) fn with_env(mut self, key: &str, value: &str) -> Self {
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    pub(crate) fn with_stdin(mut self, stdin: String) -> Self {
        self.stdin = Some(stdin);
        self
    }

    pub(crate) fn with_preserved_stdout_whitespace(mut self) -> Self {
        self.preserve_stdout_whitespace = true;
        self
    }

    pub(crate) fn summary(&self) -> CommandSummary {
        self.result_command
            .clone()
            .unwrap_or_else(|| CommandSummary {
                args: self.args.clone(),
                cwd: self.cwd.clone(),
                executable: self.executable.clone(),
            })
    }
}

pub(crate) trait StringOrElse {
    fn or_else(self, fallback: &str) -> String;
}

impl StringOrElse for String {
    fn or_else(self, fallback: &str) -> String {
        if self.is_empty() {
            fallback.to_string()
        } else {
            self
        }
    }
}

#[crate::one_copy]
pub(crate) async fn run_process_command(
    command: &ProcessCommand,
    context: &TypedOperationContext,
) -> Result<CommandOutput, TypedOperationError> {
    run_process_command_with_timeout(
        command,
        context,
        Duration::from_millis(TYPED_OPERATION_TIMEOUT_MS),
    )
    .await
}

/// [`run_process_command`] with its own time limit: the Beads view's reads and discovery give
/// up long before the typed operations' two minutes, so a held Beads lock shows as busy.
#[crate::one_copy]
pub(crate) async fn run_process_command_with_timeout(
    command: &ProcessCommand,
    context: &TypedOperationContext,
    limit: Duration,
) -> Result<CommandOutput, TypedOperationError> {
    let timeout_ms = limit.as_millis() as u64;
    let mut child = spawn_process_command(command, context)?;

    if let Some(stdin) = command.stdin.as_deref() {
        if let Some(mut child_stdin) = child.stdin.take() {
            if child_stdin.write_all(stdin.as_bytes()).await.is_err() {
                let _ = child.start_kill();
                return Ok(CommandOutput {
                    error: Some(json!({
                        "code": "stdinFailed",
                        "message": "Typed operation stdin write failed.",
                    })),
                    exit_code: 1,
                    stderr: String::new(),
                    stdout: String::new(),
                });
            }
            let _ = child_stdin.shutdown().await;
        }
    }

    let result = timeout(
        limit,
        crate::platform::child_output::wait_with_output(child),
    )
    .await;
    let output = match result {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Err(TypedOperationError::dependency_unavailable(format!(
                "Typed operation command failed: {error}"
            )))
        }
        Err(_) => return Ok(timed_out_output(timeout_ms)),
    };
    Ok(finish_command_output(
        command,
        &output.stdout,
        &output.stderr,
        output.status.code(),
    ))
}

/// What a command that ran past its time limit answers.
pub(super) fn timed_out_output(timeout_ms: u64) -> CommandOutput {
    CommandOutput {
        error: Some(json!({
            "code": "timeout",
            "message": format!("Typed operation timed out after {timeout_ms}ms."),
            "timeoutMs": timeout_ms,
        })),
        exit_code: 1,
        stderr: String::new(),
        stdout: String::new(),
    }
}

/// `git`, or the real git behind Git for Windows' launcher (`git_for_reads`).
fn is_git(executable: &str) -> bool {
    Path::new(executable)
        .file_stem()
        .is_some_and(|name| name.eq_ignore_ascii_case("git"))
}

/// The typed operation's command started with its environment, its output piped.
pub(super) fn spawn_process_command(
    command: &ProcessCommand,
    context: &TypedOperationContext,
) -> Result<tokio::process::Child, TypedOperationError> {
    let environment = typed_operation_environment(context.env_path.as_deref(), &command.env);
    let mut process = Command::new(&command.executable);
    process.current_dir(&command.cwd);
    if is_git(&command.executable) {
        let path = environment
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
            .map(|(_, value)| std::ffi::OsStr::new(value));
        let call = ghostex_paths::git_safety::git_call(
            ghostex_paths::git_safety::AskedBy::User,
            command.executable.as_ref(),
            path,
            Path::new(&command.cwd),
            &command.args,
        );
        process.args(call.args).envs(environment).envs(call.env);
    } else {
        process
            .args(&command.args)
            .envs(environment)
            .envs(ghostex_paths::git_safety::environment_for_git_users());
    }
    process
        .kill_on_drop(true)
        .stdin(if command.stdin.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .no_console_window();
    process.spawn().map_err(|error| {
        // A missing working directory also reports NotFound on Unix; only an existing one means the program is.
        if error.kind() == std::io::ErrorKind::NotFound && Path::new(&command.cwd).is_dir() {
            return TypedOperationError::command_not_found(&command.executable);
        }
        TypedOperationError::dependency_unavailable(format!(
            "Could not start typed operation command: {error}"
        ))
    })
}

/// A finished command's output as the typed operations answer it: trimmed, and an error when a
/// stream passed its limit.
pub(super) fn finish_command_output(
    command: &ProcessCommand,
    stdout_bytes: &[u8],
    stderr_bytes: &[u8],
    exit_code: Option<i32>,
) -> CommandOutput {
    /*
    CDXC:Git 2026-07-24-17:38:
    Git porcelain status uses the first two columns as data, including a
    leading space for an unstaged change. Preserve stdout exactly for those
    commands so the first path is not shifted left and truncated before the
    reviewed-file staging boundary.
    */
    let stdout_text = String::from_utf8_lossy(stdout_bytes);
    let mut stdout = if command.preserve_stdout_whitespace {
        stdout_text.to_string()
    } else {
        stdout_text.trim().to_string()
    };
    let mut stderr = String::from_utf8_lossy(stderr_bytes).trim().to_string();
    if stdout_bytes.len() > TYPED_OPERATION_STDOUT_LIMIT_BYTES {
        let truncated_stdout =
            String::from_utf8_lossy(&stdout_bytes[..TYPED_OPERATION_STDOUT_LIMIT_BYTES]);
        stdout = if command.preserve_stdout_whitespace {
            truncated_stdout.to_string()
        } else {
            truncated_stdout.trim().to_string()
        };
        return CommandOutput {
            error: Some(json!({
                "capturedBytes": TYPED_OPERATION_STDOUT_LIMIT_BYTES,
                "code": "stdoutLimitExceeded",
                "limitBytes": TYPED_OPERATION_STDOUT_LIMIT_BYTES,
                "message": format!("Typed operation stdout exceeded {TYPED_OPERATION_STDOUT_LIMIT_BYTES} bytes."),
                "stream": "stdout",
            })),
            exit_code: 1,
            stderr,
            stdout,
        };
    }
    if stderr_bytes.len() > TYPED_OPERATION_STDERR_LIMIT_BYTES {
        stderr = String::from_utf8_lossy(&stderr_bytes[..TYPED_OPERATION_STDERR_LIMIT_BYTES])
            .trim()
            .to_string();
        return CommandOutput {
            error: Some(json!({
                "capturedBytes": TYPED_OPERATION_STDERR_LIMIT_BYTES,
                "code": "stderrLimitExceeded",
                "limitBytes": TYPED_OPERATION_STDERR_LIMIT_BYTES,
                "message": format!("Typed operation stderr exceeded {TYPED_OPERATION_STDERR_LIMIT_BYTES} bytes."),
                "stream": "stderr",
            })),
            exit_code: 1,
            stderr,
            stdout,
        };
    }
    CommandOutput {
        error: None,
        exit_code: exit_code.unwrap_or(1),
        stderr,
        stdout,
    }
}

/// CDXC:PlatformSupport 2026-09-28 WHY:
/// gxserver keeps the PATH it started with, so on Windows Git or the GitHub CLI installed while Ghostex ran stayed "not installed" until a restart. Windows reads the live PATH, as agent CLI lookups do.
pub(crate) fn typed_operation_path() -> Option<String> {
    if cfg!(windows) {
        crate::platform::live_path::value().into_string().ok()
    } else {
        env::var("PATH").ok()
    }
}

pub(crate) fn typed_operation_environment(
    env_path: Option<&str>,
    extra_env: &[(String, String)],
) -> Vec<(String, String)> {
    let mut environment: Vec<(String, String)> = env::vars().collect();
    environment.retain(|(key, _)| !is_typed_operation_color_env_key(key));
    if let Some(path) = env_path {
        environment.retain(|(key, _)| key != "PATH");
        environment.push(("PATH".to_string(), path.to_string()));
    }
    for (key, value) in extra_env {
        if is_typed_operation_color_env_key(key) {
            continue;
        }
        environment.retain(|(existing_key, _)| existing_key != key);
        environment.push((key.clone(), value.clone()));
    }
    environment
}

fn is_typed_operation_color_env_key(key: &str) -> bool {
    matches!(
        key,
        "ANSI_COLORS_DISABLED" | "NO_COLOR" | "NODE_DISABLE_COLORS"
    )
}

pub(crate) fn typed_result(action: &str, command: &ProcessCommand, output: CommandOutput) -> Value {
    let mut result = Map::new();
    result.insert("action".to_string(), json!(action));
    result.insert(
        "command".to_string(),
        command_summary_json(&command.summary()),
    );
    if let Some(error) = output.error {
        result.insert("error".to_string(), error);
    }
    result.insert("exitCode".to_string(), json!(output.exit_code));
    result.insert("stderr".to_string(), json!(output.stderr));
    result.insert("stdout".to_string(), json!(output.stdout));
    Value::Object(result)
}

pub(crate) fn command_summary_json(command: &CommandSummary) -> Value {
    json!({
        "args": command.args,
        "cwd": command.cwd,
        "executable": command.executable,
    })
}

pub(crate) fn read_project_id_value(project: &Value) -> Result<String, TypedOperationError> {
    project
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| TypedOperationError::bad_request("Project is missing projectId."))
}

pub(crate) fn normalize_absolute_path_value(
    input: Option<&Value>,
    field: &str,
) -> Result<String, TypedOperationError> {
    let text = input.and_then(Value::as_str).map(str::trim).unwrap_or("");
    if text.is_empty() {
        return Err(TypedOperationError::bad_request(format!(
            "{field} must be a non-empty path."
        )));
    }
    let expanded = expand_user_path(text);
    if !expanded.is_absolute() {
        return Err(TypedOperationError::bad_request(format!(
            "{field} must be an absolute path or start with ~/"
        )));
    }
    Ok(normalize_path_string(expanded))
}

pub(crate) fn normalize_existing_directory_path_value(
    input: Option<&Value>,
    field: &str,
) -> Result<String, TypedOperationError> {
    let path = normalize_absolute_path_value(input, field)?;
    let metadata = fs::metadata(&path)
        .map_err(|_| TypedOperationError::not_found(format!("{field} does not exist: {path}")))?;
    if !metadata.is_dir() {
        return Err(TypedOperationError::bad_request(format!(
            "{field} is not a directory: {path}"
        )));
    }
    Ok(path)
}

pub(crate) fn normalize_absolute_path(
    input: Option<&Value>,
    field: &str,
) -> Result<String, TypedOperationError> {
    let text = input.and_then(Value::as_str).map(str::trim).unwrap_or("");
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

pub(crate) fn expand_user_path(input: &str) -> PathBuf {
    if input == "~" {
        return home_dir();
    }
    if let Some(rest) = input.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(input)
}

fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn normalize_path_string(path: PathBuf) -> String {
    /*
    CDXC:Projects 2026-06-22-09:35:
    Typed-operation projectPath, worktreePath, setupCommandProjectPath, and Beads directory checks must match TypeScript `path.resolve` syntax normalization. Collapse `.` and `..` without canonicalizing symlinks so registered-root equality and containment stay lexical while selected paths still get filesystem validation at the operation boundary.
    */
    let path = if path.is_absolute() {
        path
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            std::path::Component::RootDir => normalized.push(component.as_os_str()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::Normal(segment) => normalized.push(segment),
        }
    }
    if normalized.as_os_str().is_empty() {
        ".".to_string()
    } else {
        normalized.to_string_lossy().to_string()
    }
}

pub(crate) fn is_path_inside(parent_path: &str, candidate_path: &str) -> bool {
    let parent = Path::new(parent_path);
    let candidate = Path::new(candidate_path);
    if parent == candidate {
        return true;
    }
    candidate.starts_with(parent)
}

pub(crate) fn optional_relative_file_path(
    input: Option<&Value>,
) -> Result<Vec<String>, TypedOperationError> {
    if input.is_none() || input == Some(&Value::Null) || input.and_then(Value::as_str) == Some("") {
        return Ok(Vec::new());
    }
    Ok(vec![normalize_relative_file_path(input)?])
}

pub(crate) fn optional_relative_file_paths(
    input: Option<&Value>,
) -> Result<Vec<String>, TypedOperationError> {
    let Some(value) = input else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let array = value.as_array().ok_or_else(|| {
        TypedOperationError::bad_request("filePaths must be an array of relative paths.")
    })?;
    if array.len() > FILE_PATH_LIMIT {
        return Err(TypedOperationError::bad_request(
            "filePaths exceeds the 500-file limit.",
        ));
    }
    array
        .iter()
        .map(|value| normalize_relative_file_path(Some(value)))
        .collect()
}

pub(crate) fn required_relative_file_paths(
    input: Option<&Value>,
) -> Result<Vec<String>, TypedOperationError> {
    let paths = optional_relative_file_paths(input)?;
    if paths.is_empty() {
        return Err(TypedOperationError::bad_request(
            "filePaths must include at least one relative path.",
        ));
    }
    Ok(paths)
}

pub(crate) fn normalize_relative_file_path(
    input: Option<&Value>,
) -> Result<String, TypedOperationError> {
    let text = input.and_then(Value::as_str).unwrap_or("");
    if text.is_empty()
        || Path::new(text).is_absolute()
        || text.split(['/', '\\']).any(|part| part == "..")
    {
        return Err(TypedOperationError::bad_request(
            "filePath must be a relative path inside the project.",
        ));
    }
    let normalized = text
        .replace('\\', "/")
        .trim_start_matches('/')
        .trim()
        .to_string();
    if normalized.is_empty() {
        return Err(TypedOperationError::bad_request(
            "filePath must be a relative path inside the project.",
        ));
    }
    Ok(normalized)
}

pub(crate) fn normalize_git_commit_message(
    subject_input: Option<&Value>,
    body_input: Option<&Value>,
) -> Result<String, TypedOperationError> {
    let subject = normalize_required_text(subject_input, "messageSubject")?;
    let body = body_input
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let message = if let Some(body) = body {
        format!("{subject}\n\n{body}")
    } else {
        subject
    };
    if message.len() > COMMIT_MESSAGE_LIMIT_BYTES {
        return Err(TypedOperationError::bad_request(
            "Commit message exceeds the 65536-byte limit.",
        ));
    }
    Ok(format!("{message}\n"))
}

pub(crate) fn normalize_git_ref(
    input: Option<&Value>,
    field: &str,
) -> Result<String, TypedOperationError> {
    let value = normalize_required_text(input, field)?;
    if !is_allowed_git_ref(&value) {
        return Err(TypedOperationError::bad_request(format!(
            "{field} is not an allowed Git ref."
        )));
    }
    Ok(value)
}

pub(crate) fn normalize_optional_git_ref(
    input: Option<&Value>,
    field: &str,
) -> Result<Option<String>, TypedOperationError> {
    if input.is_none() || input == Some(&Value::Null) || input.and_then(Value::as_str) == Some("") {
        return Ok(None);
    }
    normalize_git_ref(input, field).map(Some)
}

pub(crate) fn is_allowed_git_ref(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '/' | '-'))
        && !value.contains("..")
        && !value.contains("//")
        && !value.ends_with('/')
}

/// Longest branch name a switch takes.
const MAX_GIT_BRANCH_NAME_BYTES: usize = 200;

/// Whether `name` is a branch name by git's own rules (`git check-ref-format --branch`), so a
/// branch such as `feat/#123-hash`, `user@thing` or one with accented letters can be switched to.
/// It is passed to git as one argument, never through a shell, so the rule only has to keep git
/// from reading it as something else: no leading dash (an option), no `refs/` prefix or `HEAD` (a
/// ref that is not a branch), and none of the characters and sequences git refuses in a ref.
///
/// CDXC:Git 2026-11-30 WHY:
/// The stricter `is_allowed_git_ref` (ASCII letters, digits and `._/-`) hid such branches from the chat's branch list and refused them when typed (review of PR #934). It stays as it is for every other Git action.
pub(crate) fn is_git_branch_name(name: &str) -> bool {
    git_branch_name_problem(name, false).is_none()
}

/// Why `name` is not taken as a branch name, in a sentence a card can show, or `None` when it is.
/// `creating`: the name was typed for a new branch.
///
/// Each kind of refusal has its own sentence: "it has a character it does not take" also
/// answered `-f`, `HEAD` and a name with a space, which have no such character (review of PR #946).
pub(crate) fn git_branch_name_problem(name: &str, creating: bool) -> Option<&'static str> {
    if name.is_empty() {
        return Some("A branch needs a name.");
    }
    if name.len() > MAX_GIT_BRANCH_NAME_BYTES {
        return Some("That branch name is too long. Pick a shorter one.");
    }
    if name.starts_with('-') {
        return Some("A branch name can't start with a dash. Pick another name.");
    }
    if name == "@" || name == "HEAD" || name.starts_with("refs/") {
        return Some("That name is one Git keeps for itself. Pick another name.");
    }
    if name.chars().any(char::is_whitespace) {
        return Some("A branch name can't have a space or a line break. Pick another name.");
    }
    if has_stray_invisible_char(name) {
        // A name typed for a new branch is no branch yet, so there is nothing to switch to in a
        // terminal: Create is told to pick another name.
        return Some(if creating {
            "This name has a character that draws nothing, so Ghostex does not take it. Pick another name."
        } else {
            "This name has a character that draws nothing, so Ghostex does not take it. Switch to that branch in a terminal instead."
        });
    }
    let git_takes_it = !name.starts_with('/')
        && !name.ends_with('/')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && !name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
        && name
            .split('/')
            .all(|part| !part.starts_with('.') && !part.ends_with(".lock"));
    if git_takes_it {
        None
    } else {
        Some("Git does not take that as a branch name. Pick another name.")
    }
}

/// `name` without the three characters that may sit inside an emoji and draw nothing on their own
/// (the two variation selectors and the zero-width joiner): what two names are compared by to
/// tell whether they read the same.
///
/// CDXC:Git 2026-11-30 WHY:
/// Review of PR #946, finding 2 (the coordinator chose to close it): after a symbol or an emoji a selector or a joiner may draw nothing, so a name with a fire emoji and the same name with U+FE0F after it, or an arrow with one, read alike. Names are compared in this form. Create is refused when it equals another branch's, and of two branches that read alike only one is listed, the one without the extra characters (`keep_one_of_look_alikes` in server/worktree_ops/session_branch.rs).
pub(crate) fn branch_name_skeleton(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    // One spelling for an accented letter too: `é` as one character and as `e` plus a combining
    // accent draw the same, so both spellings of `café` are one name here (review of PR #946).
    // The compatibility forms of a letter fold into it as well (NFKC): the small Roman numeral
    // `ⅿ`, the mathematical and fullwidth letters and the `ﬁ` ligature count as the plain
    // letters, so `ⅿain` is `main` here (review of PR #948).
    name.chars()
        .filter(|ch| !matches!(ch, '\u{FE0E}' | '\u{FE0F}' | '\u{200D}'))
        .nfkc()
        .collect()
}

/// Whether a part of `name` (between slashes and dashes) reads as a Latin word but has a Cyrillic
/// or Greek letter that draws like a Latin one in it: `main` with a Cyrillic `а`, `docs` with a
/// Greek `ο`, `e2e` with two Cyrillic `е`.
///
/// CDXC:Git 2026-11-30 WHY:
/// Review of PR #946, round 2, and of PR #948 (the coordinator chose: "hide, and refuse in Create, a name whose part mixes Latin letters with Cyrillic or Greek look-alike letters, same treatment as the selector/joiner twins", then "judge mixed alphabets per name part (between slashes and dashes), not per run of letters, so `е2е-tests`, `і18n`, `k8ѕ`, `m_а_in` are caught; `add-русский-locale` still passes"): such a name reads exactly like another one and no compare form catches it. It is left out of the branch lists and refused in Create; a branch that already has such a name can still be switched to by name and by Switch back. A part is one of these when it has a look-alike letter, every letter in it is Latin or a look-alike (so the whole part reads as Latin), and it has a Latin letter or a digit beside them. So a part with a real Cyrillic or Greek word in it passes (`русский` has letters Latin has no twin for), and so does a word written wholly in one of those alphabets with no digit. Plain-ASCII look-alikes (`rnain`) and ones that depend on the font (a Latin alpha, a dotless i, Armenian letters) are not judged: the coordinator chose to stop there.
pub(crate) fn mixes_look_alike_letters(name: &str) -> bool {
    use unicode_normalization::UnicodeNormalization as _;
    fn reads_as_latin(name: &str) -> bool {
        name.split(['/', '-']).any(|part| {
            let letters = || part.chars().filter(|ch| ch.is_alphabetic());
            letters().any(is_latin_look_alike)
                && letters().all(|ch| is_latin_letter(ch) || is_latin_look_alike(ch))
                && part
                    .chars()
                    .any(|ch| is_latin_letter(ch) || ch.is_ascii_digit())
        })
    }
    // Judged on the folded name too (NFKC, as the compare form is): the small Roman numeral `ⅿ`
    // and the `ﬁ` ligature are neither Latin letters nor look-alikes as typed, so `ⅿаіn` and
    // `ﬁх/login` passed until they were folded to `m` and `fi` first (review of PR #948). The
    // name as typed is judged as well, because folding turns the lunate sigma `ϲ` into a final
    // sigma, which draws like no Latin letter.
    let folded: String = name.nfkc().collect();
    reads_as_latin(name) || reads_as_latin(&folded)
}

fn is_latin_letter(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || (matches!(ch, '\u{00C0}'..='\u{024F}') && !matches!(ch, '\u{00D7}' | '\u{00F7}'))
}

/// A Cyrillic or Greek letter that draws like a Latin one in the usual fonts.
fn is_latin_look_alike(ch: char) -> bool {
    matches!(
        ch,
        // Cyrillic: а в е к м н о р с т у х and their capitals where those match, plus the
        // letters Latin took whole (ѕ і ј һ ԁ ԛ ԝ, the palochka) and the izhitsa (ѵ for v).
        'а' | 'е' | 'о' | 'р' | 'с' | 'у' | 'х' | 'к' | 'ѕ' | 'і' | 'ј' | 'һ' | 'ԁ' | 'ԛ' | 'ԝ' | 'ӏ' | 'ѵ'
            | 'А' | 'В' | 'Е' | 'К' | 'М' | 'Н' | 'О' | 'Р' | 'С' | 'Т' | 'У' | 'Х' | 'Ѕ' | 'І' | 'Ј' | 'Ӏ' | 'Ѵ'
            // Greek: ο ν ι κ α ρ υ, the lunate sigma (ϲ for c) and the yot (ϳ for j), and the
            // capitals that match Latin ones.
            | 'ο' | 'ν' | 'ι' | 'κ' | 'α' | 'ρ' | 'υ' | 'ϲ' | 'ϳ'
            | 'Α' | 'Β' | 'Ε' | 'Ζ' | 'Η' | 'Ι' | 'Κ' | 'Μ' | 'Ν' | 'Ο' | 'Ρ' | 'Τ' | 'Υ' | 'Χ' | 'Ϲ' | 'Ϳ'
    )
}

/// A character that draws nothing or only steers how its neighbours draw: zero-width spaces and
/// joiners, direction marks and overrides, the soft hyphen, variation selectors, filler letters
/// and the tag block.
///
/// CDXC:Git 2026-11-30 WHY:
/// Git takes these in a branch name, so Create with a zero-width space after `main` made a second branch that reads exactly `main` in every list (review of PR #934). A name carrying one is refused, and a branch that already has one is left out of the chat's branch list, where it could not be told from its twin. Accents written as a letter and a combining mark are not in here: they draw.
///
/// Two of them are part of how emoji are written, and there they are taken: the variation selector
/// right after an emoji (`❤️`, `⚠️`, `🛠️` carry U+FE0F) and the zero-width joiner between two
/// emoji (`👨‍💻`, `🏳️‍🌈`). After plain letters either one is still refused, which is where a
/// twin name would hide it (review of PR #943: `fix/❤️-heart` and `dev/👨‍💻-coder` were hidden).
fn has_stray_invisible_char(name: &str) -> bool {
    let chars: Vec<char> = name.chars().collect();
    let emoji_at = |index: Option<usize>| {
        index
            .and_then(|index| chars.get(index))
            .is_some_and(|ch| is_emoji_char(*ch))
    };
    chars.iter().enumerate().any(|(index, ch)| {
        if !is_invisible_char(*ch) {
            return false;
        }
        let before = index.checked_sub(1);
        match ch {
            '\u{FE0E}' | '\u{FE0F}' => !emoji_at(before),
            '\u{200D}' => {
                // The emoji before the joiner may carry its own selector (`🏳️‍🌈`).
                let selected = before.is_some_and(|before| {
                    matches!(chars[before], '\u{FE0E}' | '\u{FE0F}')
                        && emoji_at(before.checked_sub(1))
                });
                !((emoji_at(before) || selected) && emoji_at(Some(index + 1)))
            }
            _ => true,
        }
    })
}

/// A character of the blocks emoji come from: the symbol and pictograph blocks, the dingbats, the
/// arrows and shapes that have an emoji form, and the few lone ones (`©`, `®`, `‼`, `™`). Wide on
/// purpose: it only decides where a selector or a joiner may sit.
fn is_emoji_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00A9}'
            | '\u{00AE}'
            | '\u{203C}'
            | '\u{2049}'
            | '\u{2122}'
            | '\u{2139}'
            | '\u{2190}'..='\u{21FF}'
            | '\u{2300}'..='\u{23FF}'
            | '\u{24C2}'
            | '\u{25A0}'..='\u{27BF}'
            | '\u{2900}'..='\u{297F}'
            | '\u{2B00}'..='\u{2BFF}'
            | '\u{3030}'
            | '\u{303D}'
            | '\u{3297}'
            | '\u{3299}'
            | '\u{1F000}'..='\u{1FAFF}'
    )
}

/// Whether a branch belongs in a chat's branch list: a name [`is_git_branch_name`] takes that does
/// not mix look-alike letters of two alphabets ([`mixes_look_alike_letters`]). The remote rows
/// that can never be picked are left out where the list is read
/// (`worktree::parse_git_branch_list_with`).
pub(crate) fn is_listed_git_branch_name(name: &str) -> bool {
    is_git_branch_name(name) && !mixes_look_alike_letters(name)
}

fn is_invisible_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

pub(crate) fn normalize_git_branch_name(
    input: Option<&Value>,
    field: &str,
    creating: bool,
) -> Result<String, TypedOperationError> {
    let value = normalize_required_text(input, field)?;
    match git_branch_name_problem(&value, creating) {
        Some(problem) => Err(TypedOperationError::bad_request(problem)),
        None => Ok(value),
    }
}

pub(crate) fn normalize_git_remote_name(
    input: Option<&Value>,
) -> Result<String, TypedOperationError> {
    let value = if input.is_none() || input == Some(&Value::Null) {
        "origin".to_string()
    } else {
        normalize_required_text(input, "remoteName")?
    };
    if value.chars().enumerate().all(|(index, ch)| {
        (index == 0 && ch.is_ascii_alphanumeric())
            || (index > 0 && (ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-')))
    }) {
        return Ok(value);
    }
    Err(TypedOperationError::bad_request(
        "remoteName is not an allowed Git remote name.",
    ))
}

pub(crate) fn normalize_issue_id(input: Option<&Value>) -> Result<String, TypedOperationError> {
    let issue_id = normalize_required_text(input, "issueId")?;
    let mut chars = issue_id.chars();
    if matches!(chars.next(), Some(first) if first.is_ascii_alphanumeric())
        && issue_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ':' | '-'))
    {
        return Ok(issue_id);
    }
    Err(TypedOperationError::bad_request(
        "issueId contains unsupported characters.",
    ))
}

pub(crate) fn normalize_required_text(
    input: Option<&Value>,
    field: &str,
) -> Result<String, TypedOperationError> {
    let text = input.and_then(Value::as_str).map(str::trim).unwrap_or("");
    if text.is_empty() {
        return Err(TypedOperationError::bad_request(format!(
            "{field} must be a non-empty string."
        )));
    }
    Ok(text.to_string())
}

pub(crate) fn resolve_path_against(cwd: &str, path_text: &str) -> PathBuf {
    let path = Path::new(path_text.trim());
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        Path::new(cwd).join(path)
    };
    resolved.components().collect()
}

pub(crate) fn json_value_to_javascript_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(values) => values
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                Value::Array(_) => json_value_to_javascript_string(value),
                _ => json_value_to_javascript_string(value),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

pub(crate) fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn nullish_value_to_string(input: Option<&Value>, default_value: &str) -> String {
    match input {
        None | Some(Value::Null) => default_value.to_string(),
        Some(value) => value_to_string(value),
    }
}

pub(crate) fn normalize_nullish_required_text(
    input: Option<&Value>,
    field: &str,
    default_value: &str,
) -> Result<String, TypedOperationError> {
    match input {
        None | Some(Value::Null) => Ok(default_value.to_string()),
        Some(value) => normalize_required_text(Some(value), field),
    }
}

pub(crate) fn display_unknown_value(value: Option<&Value>) -> String {
    value
        .map(value_to_string)
        .unwrap_or_else(|| "undefined".to_string())
}
