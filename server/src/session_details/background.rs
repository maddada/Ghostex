//! Stopping background commands a session's agent started, and reading their latest activity.
//!
//! CDXC:SessionDetails 2026-10-25 DECISION:
//! User (Q11): background tasks get stop buttons like Claude Desktop's, with the finished ones under a fold. Claude has no way to be asked from outside, so the stop ends the command's own processes: the shell under the session's Claude whose output file is the task's (`…/tasks/<task id>.output`, which Claude opens as the shell's output), and everything that shell started. Tested 2026-10-25: Claude then reports "Background command … failed with exit code 143" and takes a short turn to react, as when a command ends by itself. Only processes under the session's own Claude are ever touched.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::session_chat_terminal_activity::SessionChatBackgroundTask;

/// Maximum bytes read from the tail of a background task's output file for its latest activity.
const LATEST_ACTIVITY_TAIL_BYTES: u64 = 4096;
/// Maximum visible characters kept for a task's latest activity line.
const MAX_LATEST_ACTIVITY_CHARS: usize = 120;

fn cut_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}\u{2026}", text[..end].trim_end()),
        None => text.to_string(),
    }
}

/// Extracts the most recent non-empty output line from raw task output, stripping ANSI sequences
/// and collapsing carriage-return progress updates.
pub(crate) fn latest_activity_from_text(text: &str) -> Option<String> {
    let cleaned = crate::session_chat_options::strip_ansi_sgr(text);
    for raw_line in cleaned.lines().rev() {
        let segment = raw_line
            .rsplit('\r')
            .map(str::trim)
            .find(|part| !part.is_empty());
        let Some(segment) = segment else {
            continue;
        };
        let normalized: String = segment
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let collapsed = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            return Some(cut_chars(&collapsed, MAX_LATEST_ACTIVITY_CHARS));
        }
    }
    None
}

/// The latest output line of background task `task_id`, read from the output file `path` names.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// The path can come from the transcript (the launch's result text, which for a command that went to the background late also holds what the command printed), so it is read only when it is that task's own `…/tasks/<task id>.output` and a regular file: any other path would show the last line of a file the task never wrote, and opening a named pipe waits for a writer and never returns.
pub(crate) fn read_task_latest_activity(path: &Path, task_id: &str) -> Option<String> {
    if !is_task_output(path, task_id) || !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    read_latest_activity_from_file(path)
}

/// Reads the latest non-empty output line from the tail of `path`, if it is an existing file.
fn read_latest_activity_from_file(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len == 0 {
        return None;
    }
    let start = len.saturating_sub(LATEST_ACTIVITY_TAIL_BYTES);
    if start > 0 {
        file.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut bytes = Vec::with_capacity((len - start) as usize);
    file.take(LATEST_ACTIVITY_TAIL_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    // When we started mid-file, drop the partial first line unless there is only one line.
    let slice = if start > 0 {
        text.split_once('\n').map(|(_, rest)| rest).unwrap_or(&text)
    } else {
        &text
    };
    latest_activity_from_text(slice)
}

/// User-facing name for an agent id when wording stop-support notes.
pub(crate) fn agent_display_name(agent: Option<&str>) -> &'static str {
    match crate::agents::identity::normalize_agent_id(agent).as_deref() {
        Some("claude") => "Claude Code",
        Some("openclaude") => "OpenClaude",
        Some("codex") => "Codex",
        Some("opencode") => "OpenCode",
        Some("grok") => "Grok",
        Some("pi") => "Pi",
        Some("omp") => "OMP",
        Some("antigravity") => "Antigravity",
        Some("cursor") => "Cursor",
        Some("hermes") => "Hermes",
        Some("empryo") => "Empryo",
        Some("gemini") => "Gemini",
        Some("copilot") => "Copilot",
        _ => "This agent",
    }
}

/// Whether Ghostex can stop background work for `agent` on this platform, and why not when false.
pub(crate) fn agent_stop_support(agent: Option<&str>) -> (bool, Option<String>) {
    let normalized = crate::agents::identity::normalize_agent_id(agent);
    match normalized.as_deref() {
        Some("opencode") => (true, None),
        Some("claude" | "openclaude") => {
            #[cfg(unix)]
            {
                (true, None)
            }
            #[cfg(not(unix))]
            {
                (
                    false,
                    Some("Stopping background work isn't available on Windows yet.".to_string()),
                )
            }
        }
        _ => {
            let name = agent_display_name(agent);
            (
                false,
                Some(format!("{name} doesn't support stopping background work.")),
            )
        }
    }
}

/// Resolves the live agent process id for `session`, covering both Native (ACP) and Terminal (zmx)
/// sessions.
pub(crate) fn agent_pid_for_session(
    home: &Path,
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> Option<i64> {
    if let Some(pid) = crate::acp::channel::channel_state(project_id, session_id)
        .and_then(|state| state.get("childPid").and_then(Value::as_i64))
        .filter(|pid| *pid > 0)
    {
        return Some(pid);
    }
    let zmx_name = crate::zmx::provider_zmx_session_name(session).ok()?;
    let identities =
        crate::zmx::read_zmx_session_process_identities(&[zmx_name.clone()], home).ok()?;
    identities
        .get(&zmx_name)
        .and_then(|identity| identity.process_id)
}

/// The processes below `root`, nearest first.
#[cfg(unix)]
fn descendants(root: i64) -> Result<Vec<i64>, String> {
    let output = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid="])
        .output()
        .map_err(|error| format!("The process list couldn't be read: {error}"))?;
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut columns = line.split_whitespace();
        if let (Some(Ok(pid)), Some(Ok(ppid))) = (
            columns.next().map(str::parse::<i64>),
            columns.next().map(str::parse::<i64>),
        ) {
            children.entry(ppid).or_default().push(pid);
        }
    }
    let mut found = Vec::new();
    let mut seen = HashSet::from([root]);
    let mut queue = VecDeque::from([root]);
    while let Some(pid) = queue.pop_front() {
        for child in children.get(&pid).into_iter().flatten() {
            if seen.insert(*child) {
                found.push(*child);
                queue.push_back(*child);
            }
        }
    }
    Ok(found)
}

fn task_id_from_output_path(path: &Path) -> Option<&str> {
    if path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        != Some("tasks")
    {
        return None;
    }
    let file_name = path.file_name().and_then(|name| name.to_str())?;
    let stem = file_name.strip_suffix(".output")?;
    (!stem.is_empty()
        && stem
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
    .then_some(stem)
}

fn is_task_output(path: &Path, task_id: &str) -> bool {
    task_id_from_output_path(path) == Some(task_id)
}

/// Maps each Claude task id currently held open by a descendant of `agent_pid` to its output file.
#[cfg(unix)]
fn find_task_output_paths(agent_pid: i64) -> HashMap<String, PathBuf> {
    let Ok(below) = descendants(agent_pid) else {
        return HashMap::new();
    };
    let mut paths = HashMap::new();
    for pid in below {
        for path in crate::zmx::process_open_file_paths(pid) {
            if let Some(task_id) = task_id_from_output_path(&path) {
                paths.entry(task_id.to_string()).or_insert(path);
            }
        }
    }
    paths
}

#[cfg(not(unix))]
fn find_task_output_paths(_agent_pid: i64) -> HashMap<String, PathBuf> {
    HashMap::new()
}

/// Fills missing `latest_activity` lines on running Claude background tasks by locating open
/// `…/tasks/<task_id>.output` files under the session's live Claude process.
pub(crate) fn enrich_claude_tasks_latest_activity(
    tasks: &mut [SessionChatBackgroundTask],
    home: &Path,
    project_id: &str,
    session_id: &str,
    session: &Value,
) {
    if !tasks.iter().any(|task| task.latest_activity.is_none()) {
        return;
    }
    let Some(agent_pid) = agent_pid_for_session(home, project_id, session_id, session) else {
        return;
    };
    let open_paths = find_task_output_paths(agent_pid);
    if open_paths.is_empty() {
        return;
    }
    for task in tasks.iter_mut() {
        if task.latest_activity.is_none() {
            if let Some(path) = open_paths.get(&task.id) {
                task.latest_activity = read_task_latest_activity(path, &task.id);
            }
        }
    }
}

#[cfg(unix)]
fn terminate_holders(holders: &[i64]) -> Result<(), String> {
    // The shell and everything it started; the shell first so it cannot start anything new.
    let mut targets: Vec<i64> = Vec::new();
    for holder in holders {
        if !targets.contains(holder) {
            targets.push(*holder);
        }
        for pid in descendants(*holder)? {
            if !targets.contains(&pid) {
                targets.push(pid);
            }
        }
    }
    let own = i64::from(std::process::id());
    for pid in targets {
        // Never a process group (0 or below), init or gxserver itself, whatever the process list said.
        if pid <= 1 || pid == own {
            continue;
        }
        if let Ok(pid) = i32::try_from(pid) {
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
    Ok(())
}

/// Ends background command `task_id` running under `agent_pid`.
#[cfg(unix)]
pub(super) fn stop_background_task_for_pid(agent_pid: i64, task_id: &str) -> Result<(), String> {
    let below = descendants(agent_pid)?;
    let holders: Vec<i64> = below
        .iter()
        .copied()
        .filter(|pid| {
            crate::zmx::process_open_file_paths(*pid)
                .iter()
                .any(|path| is_task_output(path, task_id))
        })
        .collect();
    if holders.is_empty() {
        return Err("That command has already ended.".to_string());
    }
    terminate_holders(&holders)
}

/// Ends the background commands `listed` running under `agent_pid` (a descendant holding one of
/// their `…/tasks/<id>.output` files open), returning the number of distinct task ids stopped.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// Claude gives every shell command a `tasks/<id>.output` file, the one it is running in the turn right now too (seen in a Native Claude chat: the foreground command's shell has it as stdout). Ending every holder under the agent therefore also ended the command Claude was in the middle of. Stop all takes the task ids the chat lists as background work (the transcript's launches, `read_claude_background_tasks`) and ends only their holders.
#[cfg(unix)]
pub(super) fn stop_all_background_tasks_for_pid(
    agent_pid: i64,
    listed: &HashSet<String>,
) -> Result<usize, String> {
    if listed.is_empty() {
        return Err("No running background commands were found.".to_string());
    }
    let below = descendants(agent_pid)?;
    let mut holders: Vec<i64> = Vec::new();
    let mut task_ids: HashSet<String> = HashSet::new();
    for pid in below {
        let mut matched = false;
        for path in crate::zmx::process_open_file_paths(pid) {
            if let Some(id) = task_id_from_output_path(&path).filter(|id| listed.contains(*id)) {
                task_ids.insert(id.to_string());
                matched = true;
            }
        }
        if matched {
            holders.push(pid);
        }
    }
    if holders.is_empty() {
        return Err("No running background commands were found.".to_string());
    }
    terminate_holders(&holders)?;
    Ok(task_ids.len().max(1))
}

#[cfg(not(unix))]
pub(super) fn stop_background_task_for_pid(_agent_pid: i64, _task_id: &str) -> Result<(), String> {
    Err("Stopping a background command isn't available on Windows yet.".to_string())
}

#[cfg(not(unix))]
pub(super) fn stop_all_background_tasks_for_pid(
    _agent_pid: i64,
    _listed: &HashSet<String>,
) -> Result<usize, String> {
    Err("Stopping background work isn't available on Windows yet.".to_string())
}
