//! Reads Claude's messages: their text, their errors, and what a tool call does.

use super::*;

/// How long the chat's Native host trusts gxserver's last answer on what it was handed to read.
const HANDED_READS_CACHE: Duration = Duration::from_secs(5);

pub(super) fn extract_claude_message_text(msg: &Value) -> String {
    if let Some(text) = msg.get("result").and_then(Value::as_str) {
        if !text.trim().is_empty() {
            return text.trim().to_string();
        }
    }
    match msg.pointer("/message/content") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

/// Whether a Claude `result` represents a normal interrupted turn rather than a failure.
///
/// `aborted_streaming` / `aborted_tools` mean the turn was stopped even under a `success`
/// envelope with `is_error: false`. When Ghostex itself interrupted the running turn (Stop,
/// Interrupt & Send, play on a queued message, or switch to Terminal), Claude Code can also
/// finish that turn with `subtype: "error_during_execution"` and `is_error: true` (without an
/// API error status or code); treat that as a normal interrupted end instead of an error.
pub(super) fn claude_result_is_interrupted(
    terminal_reason: Option<&str>,
    subtype: Option<&str>,
    api_error_status: Option<u64>,
    result_error_code: Option<&str>,
    result_is_error: bool,
    turn_interrupt_requested: bool,
) -> bool {
    let reason_is_abort = terminal_reason.is_some_and(|reason| {
        let lower = reason.to_ascii_lowercase();
        lower.contains("abort") || lower.contains("interrupt") || lower.contains("cancel")
    });
    let subtype_is_abort = subtype.is_some_and(|sub| {
        let lower = sub.to_ascii_lowercase();
        lower.contains("interrupt") || lower.contains("cancel") || lower.contains("abort")
    });
    let interrupted_error_result = turn_interrupt_requested
        && api_error_status.is_none()
        && result_error_code.is_none()
        && (result_is_error
            || subtype.is_some_and(|sub| sub.eq_ignore_ascii_case("error_during_execution")));
    reason_is_abort || subtype_is_abort || interrupted_error_result
}

/// What a Claude `result`'s `terminal_reason` means when the turn ended without finishing, or
/// `None` for a normal end (`completed`, the abort reasons, or a reason this build does not know).
pub(super) fn claude_terminal_reason_error(reason: &str) -> Option<&'static str> {
    const CONTEXT_FULL: &str = "This chat is full. Compact it or start a new chat to keep going.";
    Some(match reason {
        "api_error" => "Claude gave up after repeated API errors.",
        "malformed_tool_use_exhausted" => "Claude gave up after repeated malformed tool calls.",
        "budget_exhausted" => "Claude stopped: the turn's token budget ran out.",
        "structured_output_retry_exhausted" => {
            "Claude could not produce the requested structured output."
        }
        "tool_deferred_unavailable" => {
            "Claude could not resume a deferred tool call: the tool is no longer available."
        }
        "turn_setup_failed" => "Claude could not start the turn.",
        "blocking_limit" | "prompt_too_long" => CONTEXT_FULL,
        "rapid_refill_breaker" => {
            "This chat got long again right after compacting. Start a new chat to keep going."
        }
        "image_error" => "Claude stopped: an image in the conversation could not be processed.",
        "model_error" => "Claude stopped: the model returned an error.",
        _ => return None,
    })
}

/// The context window of the model the conversation runs on, from a `result`'s `modelUsage`.
///
/// `modelUsage` has one entry per model the process used in the turn, including small side calls
/// (a Haiku title or a web-fetch summary), in the order the process first used them. The entry
/// for the session's model wins (matched without the `[1m]` suffix); with no match, the largest
/// window, since side models never have a bigger one than the main model.
pub(super) fn claude_main_context_window(
    model_usage: &serde_json::Map<String, Value>,
    current_model: Option<&str>,
) -> Option<u64> {
    let window = |entry: &Value| {
        entry
            .get("contextWindow")
            .and_then(Value::as_u64)
            .filter(|cw| *cw > 0)
    };
    let bare = |model: &str| {
        model
            .trim()
            .trim_end_matches("[1m]")
            .trim_end_matches("[1M]")
            .to_ascii_lowercase()
    };
    if let Some(current) = current_model.map(bare).filter(|m| !m.is_empty()) {
        if let Some(cw) = model_usage
            .iter()
            .find(|(model, _)| bare(model) == current)
            .and_then(|(_, entry)| window(entry))
        {
            return Some(cw);
        }
    }
    model_usage.values().filter_map(window).max()
}

pub(super) fn is_claude_auth_error(error_code: Option<&str>, text: &str) -> bool {
    if error_code.is_some_and(|c| c.eq_ignore_ascii_case("authentication_failed")) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("failed to authenticate")
        || lower.contains("oauth session expired")
        || lower.contains("oauth token revoked")
        || lower.contains("please run /login")
        || (lower.contains("401") && lower.contains("authentication_error"))
}

/// Claude Code's words for a computer with no Claude login at all ("Not logged in · Please run
/// /login"), as opposed to a login that expired or was revoked.
///
/// CDXC:AgentProviders 2026-12-10 WHY: the restart-and-replay on an auth error is for a stale in-memory token while a fresh login is on disk. Claude has already recorded the turn when it answers, so the replay on the resumed conversation is a second identical user turn; with no login at all the restart cannot help, and the fresh-install smoke's first chat showed the message twice, each with "Not logged in". The sign-in card's own flow restarts the session once a login is saved (session_chat_account_sign_in.rs), so nothing is retyped then either.
pub(super) fn claude_text_says_not_logged_in(text: &str) -> bool {
    text.to_ascii_lowercase().contains("not logged in")
}

/// Claude Code's words for a sign-in the server revoked ("OAuth token revoked", or the API's own
/// "OAuth token has been revoked"). The API answers it with a 403, like a refusal of access.
pub(super) fn claude_text_says_token_revoked(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("token revoked") || lower.contains("token has been revoked")
}

pub(super) fn claude_tool_kind(tool_name: &str) -> &'static str {
    match tool_name {
        "Read" | "Glob" | "Grep" | "LS" | "TaskList" | "TaskGet" | "TodoRead" => "read",
        "WebSearch" | "WebFetch" => "fetch",
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "edit",
        _ => "execute",
    }
}

/// Whether a read Claude flagged for being outside the project names only files Ghostex itself
/// gave this chat: its attachment folders, and what the chat's coordinator handed it.
///
/// A handed path is compared as gxserver stored it, already resolved when it was handed: a
/// folder that has since moved, or been replaced by a link to another place, simply stops
/// matching, because the read is resolved through that link and lands elsewhere. `cache` keeps
/// gxserver's answer for a few seconds, so a run of reads asks once.
pub(super) fn handed_read(
    input: &Value,
    cwd: &Path,
    endpoint: Option<&GxserverEndpoint>,
    cache: &mut Option<(Instant, Vec<(PathBuf, bool)>)>,
) -> bool {
    let mut folders = super::allowed_acp_image_dirs(&crate::paths::get_gxserver_paths(None));
    if read_stays_inside(input, cwd, &folders, &[]) {
        return true;
    }
    let Some(endpoint) = endpoint else {
        return false;
    };
    let attachments = folders.len();
    let mut check = |grants: &[(PathBuf, bool)]| {
        folders.truncate(attachments);
        let mut files = Vec::new();
        for (path, is_folder) in grants {
            if *is_folder {
                folders.push(path.clone());
            } else {
                files.push(path.clone());
            }
        }
        read_stays_inside(input, cwd, &folders, &files)
    };
    if let Some((at, grants)) = cache.as_ref() {
        if at.elapsed() < HANDED_READS_CACHE {
            // A miss on an answer more than a second old asks again: a brief may just have come.
            if check(grants) || at.elapsed() < Duration::from_secs(1) {
                return check(grants);
            }
        }
    }
    let grants = endpoint.read_grants("claude");
    let handed = check(&grants);
    *cache = Some((Instant::now(), grants));
    handed
}

/// Lists canonicalized sibling git worktree roots for `cwd` using NUL-delimited `--porcelain -z`
/// records so paths containing newlines cannot inject synthetic `worktree ...` entries (CWE-20).
fn sibling_git_worktree_roots(cwd: &Path) -> Vec<PathBuf> {
    let Ok(output) = crate::platform::git_program::own_git_command(
        cwd,
        &["worktree", "list", "--porcelain", "-z"],
    )
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let mut roots = Vec::new();
    for record in output.stdout.split(|b| *b == 0) {
        let Some(raw) = record.strip_prefix(b"worktree ") else {
            continue;
        };
        if raw.is_empty() {
            continue;
        }
        #[cfg(unix)]
        let path = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(std::ffi::OsStr::from_bytes(raw))
        };
        #[cfg(not(unix))]
        let path = match std::str::from_utf8(raw) {
            Ok(text) => PathBuf::from(text),
            Err(_) => continue,
        };
        let Ok(resolved) = path.canonicalize() else {
            continue;
        };
        if !roots.contains(&resolved) {
            roots.push(resolved);
        }
    }
    roots
}

/// Whether a Glob pattern tries to escape the base directory via an absolute path, home tilde,
/// Windows drive prefix, parent-directory `..` segment, or brace-expanded escape.
fn glob_pattern_escapes_base(pat: &str) -> bool {
    if pat != pat.trim()
        || Path::new(pat).is_absolute()
        || pat.starts_with(['/', '\\', '~'])
        || pat.as_bytes().get(1) == Some(&b':')
    {
        return true;
    }
    if pat
        .split(['{', '}', ','])
        .any(|branch| branch.starts_with(['/', '\\', '~']) || Path::new(branch).is_absolute())
    {
        return true;
    }
    pat.split(['/', '\\', '{', '}', ','])
        .any(|seg| seg == ".." || seg.starts_with('~') || seg.as_bytes().get(1) == Some(&b':'))
}

/// Whether a read-only tool call on a `--read-only` thread reads only allowed workspace paths:
/// `cwd`, sibling git worktrees of `cwd`, `~/.local/share/agent-work`, and
/// `~/.cache/ghostex-builds`, while hard-denying all secret folders (`home_secret_paths`) and
/// gxserver private files (`gxserver_private_paths_resolved`) (CDXC:Coordinators 2026-12-27 SAF-3).
pub(super) fn read_only_workspace_read(tool_name: &str, input: &Value, cwd: &Path) -> bool {
    if tool_name == "Glob" {
        if let Some(pat) = input.get("pattern").and_then(Value::as_str) {
            if !pat.is_empty() && glob_pattern_escapes_base(pat) {
                return false;
            }
        }
    }
    let mut denied = crate::agents::home_secret_paths();
    denied.extend(crate::agents::gxserver_private_paths_resolved());

    let mut allowed_folders: Vec<PathBuf> = Vec::new();
    if let Ok(real_cwd) = cwd.canonicalize() {
        allowed_folders.push(real_cwd);
    }
    for wt in sibling_git_worktree_roots(cwd) {
        if !allowed_folders.contains(&wt) {
            allowed_folders.push(wt);
        }
    }
    let home = crate::resume_lookup::home_dir();
    if home.is_absolute() {
        for rel in [".local/share/agent-work", ".cache/ghostex-builds"] {
            let candidate = home.join(rel);
            if let Ok(real) = candidate.canonicalize() {
                if !allowed_folders.contains(&real) {
                    allowed_folders.push(real);
                }
            }
        }
    }
    if allowed_folders.is_empty() {
        return false;
    }

    let mut resolved_targets: Vec<PathBuf> = Vec::new();
    for key in ["file_path", "path", "notebook_path"] {
        let Some(raw) = input.get(key).and_then(Value::as_str) else {
            continue;
        };
        if raw.is_empty() {
            continue;
        }
        // Reject leading/trailing whitespace so the authorized path always matches the exact
        // path forwarded to the tool.
        if raw != raw.trim() {
            return false;
        }
        let Some(resolved) =
            super::super::approval::resolve_path_with_symlinks(Path::new(raw), cwd)
        else {
            return false;
        };
        resolved_targets.push(resolved);
    }
    // Tools like Glob / Grep / LS default to `cwd` when no path field is supplied.
    if resolved_targets.is_empty() {
        if let Ok(real_cwd) = cwd.canonicalize() {
            resolved_targets.push(real_cwd);
        } else {
            return false;
        }
    }
    for target in &resolved_targets {
        // Reject both targets inside a denied path and ancestors that contain one (so recursive
        // search tools like Grep/Glob cannot traverse into a denied secret folder).
        if denied
            .iter()
            .any(|secret| target.starts_with(secret) || secret.starts_with(target))
        {
            return false;
        }
        if !allowed_folders.iter().any(|root| target.starts_with(root)) {
            return false;
        }
    }
    true
}

pub(super) fn claude_tool_summary(tool_name: &str, input: &Value) -> String {
    if tool_name == "ExitPlanMode" {
        return "Approve plan and start implementing".to_string();
    }
    [
        "command",
        "file_path",
        "path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "description",
    ]
    .iter()
    .find_map(|k| input.get(*k).and_then(Value::as_str))
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_string)
    .unwrap_or_else(|| tool_name.to_string())
}

pub(super) fn build_claude_user_content(
    paths: &crate::paths::GxserverPaths,
    text: &str,
    image_paths: &[String],
) -> Result<Vec<Value>, String> {
    let mut content = Vec::new();
    for raw in image_paths {
        let (bytes, mime) = super::read_validated_acp_image(paths, raw)?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": mime,
                "data": encoded,
            }
        }));
    }
    if !text.trim().is_empty() || content.is_empty() {
        content.push(json!({
            "type": "text",
            "text": text,
        }));
    }
    Ok(content)
}

#[cfg(test)]
mod read_only_tests {
    use super::*;

    #[test]
    fn glob_pattern_escapes_are_rejected_while_grep_regex_works() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path();

        assert!(read_only_workspace_read(
            "Glob",
            &json!({ "pattern": "**/*.rs" }),
            cwd
        ));
        assert!(!read_only_workspace_read(
            "Glob",
            &json!({ "pattern": "/etc/**" }),
            cwd
        ));
        assert!(!read_only_workspace_read(
            "Glob",
            &json!({ "pattern": "../../../../etc/*" }),
            cwd
        ));
        assert!(!read_only_workspace_read(
            "Glob",
            &json!({ "pattern": "~/.ssh/*" }),
            cwd
        ));
        assert!(!read_only_workspace_read(
            "Glob",
            &json!({ "pattern": "{/etc/*,src/*}" }),
            cwd
        ));
        assert!(!read_only_workspace_read(
            "Glob",
            &json!({ "pattern": "{../etc/*,src/*}" }),
            cwd
        ));
        // Grep pattern is a regex, not a filesystem path.
        assert!(read_only_workspace_read(
            "Grep",
            &json!({ "pattern": "/api/readCoordinator" }),
            cwd
        ));
        assert!(read_only_workspace_read(
            "Grep",
            &json!({ "pattern": "foo\\.\\.bar" }),
            cwd
        ));
    }
}
