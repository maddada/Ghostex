//! A session's background commands: which agents can stop them, the agent's own process, and each
//! command's latest activity line. The stop itself is `background_stop.rs`.
//!
//! CDXC:SessionDetails 2026-11-29 DECISION:
//! User (Q11): background tasks get stop buttons like Claude Desktop's, with the finished ones under a fold. User (Q172, "No button on watches", supersedes Q11 for watches only): Claude's watches (its Monitor tool) get no stop button and Stop background work leaves them, because no process can be proved to be a watch; the row says to ask Claude to stop them. Claude has no way to be asked from outside, so the stop ends the command's own processes: the shell under the session's Claude whose output file is the task's (`…/tasks/<task id>.output`, which Claude opens as the shell's output), and everything that shell started. Tested 2026-11-28: Claude then reports "Background command … failed with exit code 144" and takes a short turn to react, as when a command ends by itself. Only processes under the session's own Claude are ever touched.

#![cfg_attr(not(unix), allow(dead_code))]

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::session_chat_terminal_activity::SessionChatBackgroundTask;
use crate::zmx::RoundProcessList;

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
/// The path can come from the transcript (the launch's result text, which for a command that went to the background late also holds what the command printed), so it is read only when it is that task's own `…/tasks/<task id>.output` and a regular file: any other path would show the last line of a file the task never wrote, and opening a named pipe waits for a writer and never returns. The file is opened without waiting and the check is made on the opened file, so a path swapped for a pipe between a check and the open cannot hold the read either. The open does not follow a link in the file's place, and a transcript's path is read only from a folder the agent's own processes keep task files in (`confined_transcript_path`): a command could print "Output is being written to: /x/tasks/<its id>.output" with a link there to any file, and its last line showed in the chat (reviews of GitHub #824).
fn read_task_latest_activity(path: &Path, task_id: &str) -> Option<String> {
    if !is_task_output(path, task_id) {
        return None;
    }
    read_latest_activity_from_file(path)
}

/// Opens `path` for reading when it is a regular file, never through a link in the file's place
/// and without ever waiting on a pipe or a device.
fn open_regular_file(path: &Path) -> Option<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_NOFOLLOW);
    }
    let file = options.open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// Reads the latest non-empty output line from the tail of `path`, if it is a regular file.
fn read_latest_activity_from_file(path: &Path) -> Option<String> {
    let mut file = open_regular_file(path)?;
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

/// What the chat is told when the only background work left is watches.
pub(crate) const WATCHES_NOT_STOPPABLE: &str =
    "Ghostex can't stop Claude's watches. Ask Claude to stop them.";

/// Whether the chat offers "Stop background work" for `agent`'s running background `tasks`
/// (`count` is how many the agent says are running), and why not when false.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// Review of GitHub #824. A watch (Claude's Monitor) sends what it prints straight to Claude and writes no `…/tasks/<id>.output`, so there is no process a stop can tell is its own: the stop answered "already ended" for a running watch, and Stop background work counted it as stopped. Reporting it as still running would tell the user to try again something that can never work, so stopping is not offered for watches at all: with only watches running the row says why, a watch's own row has no stop button (packages/gx-chat-core/src/extras/session_details/document.rs), and Stop background work ends the commands and leaves the watches (http.rs).
pub(crate) fn stop_support_for_tasks(
    agent: Option<&str>,
    tasks: &[SessionChatBackgroundTask],
    count: u64,
) -> (bool, Option<String>) {
    let (supported, reason) = agent_stop_support(agent);
    let only_watches = !tasks.is_empty()
        && count <= tasks.len() as u64
        && tasks.iter().all(|task| task.kind == "monitor");
    if supported && only_watches {
        return (false, Some(WATCHES_NOT_STOPPABLE.to_string()));
    }
    (supported, reason)
}

/// The process of the session's own Claude, for a Native chat (the host's child) and a Terminal
/// one (the agent the process scan finds below the session's zmx daemon).
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// Review of GitHub #824: this pid is the root every stop works below, so it is only ever a live Claude. A Native host that says its child exited gives none (its `childPid` is cleared a moment later), and a Terminal session whose scan names another agent (Codex started in the same terminal after Claude was quit) gives none, rather than reading that agent's tree as Claude's.
pub(crate) fn agent_pid_for_session(
    home: &Path,
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> Option<i64> {
    if let Some(state) = crate::acp::channel::channel_state(project_id, session_id) {
        if state.get("childExited").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        return state
            .get("childPid")
            .and_then(Value::as_i64)
            .filter(|pid| *pid > 0);
    }
    let zmx_name = crate::zmx::provider_zmx_session_name(session).ok()?;
    let identities =
        crate::zmx::read_zmx_session_process_identities(&[zmx_name.clone()], home).ok()?;
    let identity = identities.get(&zmx_name)?;
    matches!(
        crate::agents::identity::normalize_agent_id(identity.agent_id.as_deref()).as_deref(),
        Some("claude" | "openclaude")
    )
    .then_some(identity.process_id)
    .flatten()
    .filter(|pid| *pid > 0)
}

/// Whether any of the background jobs a Native Claude chat's transcript lists as running still
/// runs: the transcript names it, and a process below the chat's Claude holds its output open.
/// BLOCKING.
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// A Native chat has no terminal footer, so the background marker the idle watch reads (`backgroundWorkDetectedAt`) never exists there, and a thread (G0510) was told twice that its job "looks finished" while the job still waited in a build queue. The transcript alone is not enough: a command moved to the background after its time limit can end without a record (session_chat_claude_background.rs), so the processes decide. Where they can't be read (Windows, a host that does not answer) the transcript's word counts, so a job is only called finished once it is known to have ended.
fn native_claude_job_runs(session: &Value, round: Option<&RoundProcessList>) -> bool {
    if !crate::acp::session_is_non_cli(session)
        || crate::presentation::effective_lifecycle_state(session) != "running"
        || !matches!(
            crate::session_chat_composer::session_chat_composer_agent_id(session).as_deref(),
            Some("claude" | "openclaude")
        )
    {
        return false;
    }
    let tasks = crate::session_chat_claude_fleet::read_claude_background_tasks(session, u64::MAX)
        .unwrap_or_default();
    if tasks.is_empty() {
        return false;
    }
    let host = || {
        crate::acp::channel::channel_state(
            session.get("projectId")?.as_str()?,
            session.get("sessionId")?.as_str()?,
        )
    };
    let state = host();
    // Its jobs, watches included, ended with it.
    if state
        .as_ref()
        .is_some_and(|state| state["childExited"] == true)
    {
        return false;
    }
    let key = (
        session
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        session
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    );
    any_job_runs(
        &tasks,
        native_job_outputs(&key, state.as_ref(), &tasks, round).as_ref(),
    )
}

/// Whether a job the session's agent keeps in its own list still runs: a Native Claude chat's
/// (`native_claude_job_runs`) or a command Codex left running. Every other agent's jobs show in
/// the session's activity (`session_background_work_detected_at`). BLOCKING.
///
/// CDXC:Coordinators 2026-12-26 WHY:
/// Codex records a background command's end only when it hears of it, so the command also has to be found among the session's processes; where those can't be read its record counts, as for Claude.
pub(crate) fn agent_job_runs(session: &Value) -> bool {
    job_runs(session, None)
}

/// [`agent_job_runs`] for a round that asks about many sessions one after the other: they share
/// `round`'s process list.
pub(crate) fn agent_job_runs_in_round(session: &Value, round: &RoundProcessList) -> bool {
    job_runs(session, Some(round))
}

fn job_runs(session: &Value, round: Option<&RoundProcessList>) -> bool {
    if native_claude_job_runs(session, round) {
        return true;
    }
    if crate::presentation::effective_lifecycle_state(session) != "running"
        || crate::session_chat_composer::session_chat_composer_agent_id(session).as_deref()
            != Some("codex")
    {
        return false;
    }
    let tasks = super::codex::read_codex_running_background_tasks(session);
    if tasks.is_empty() {
        return false;
    }
    let Ok(zmx_name) = crate::zmx::provider_zmx_session_name(session) else {
        return true;
    };
    tasks.iter().any(|task| {
        let command = task.title.trim_end_matches('\u{2026}').trim();
        super::own_scripts::session_command_runs(&zmx_name, command).unwrap_or(true)
    })
}

/// `open` is every task output a process holds open, `None` when that can't be known.
///
/// CDXC:Coordinators 2026-12-26 WHY:
/// A watch (Claude's Monitor) writes no output file, so no open file shows that it runs: a thread that waited on a Monitor alone was told its job looked finished. Claude records its end itself, so a listed watch runs as long as its Claude does.
fn any_job_runs(
    tasks: &[SessionChatBackgroundTask],
    open: Option<&HashMap<String, PathBuf>>,
) -> bool {
    open.map_or(!tasks.is_empty(), |open| {
        tasks
            .iter()
            .any(|task| task.kind == "monitor" || open.contains_key(&task.id))
    })
}

#[derive(Clone)]
struct OpenOutputsEntry {
    read_at: Instant,
    pid: Option<i64>,
    paths: HashMap<String, PathBuf>,
    // A command may end without a transcript record. Only remember its absence
    // for this launch, since a later command could have the same task ID.
    missing: HashMap<String, String>,
}

impl OpenOutputsEntry {
    fn already_missing(&self, task: &SessionChatBackgroundTask) -> bool {
        self.missing.get(&task.id) == Some(&task.started_at)
    }

    fn fresh_for(&self, tasks: &[SessionChatBackgroundTask]) -> bool {
        self.read_at.elapsed() < OPEN_OUTPUTS_FRESH_FOR
            && (!cfg!(target_os = "linux")
                || tasks.iter().all(|task| {
                    task.kind == "monitor"
                        || self.paths.contains_key(&task.id)
                        || self.already_missing(task)
                }))
    }
}

type OpenOutputsCache = Mutex<HashMap<SessionKey, OpenOutputsEntry>>;

fn open_outputs_cache() -> &'static OpenOutputsCache {
    static CACHE: OnceLock<OpenOutputsCache> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// The task outputs held open below a Native chat's running Claude, from its host's `state`,
/// reusing the 5-second per-session cache shared with `open_task_outputs` (invalidated if
/// `childPid` changes).
fn native_job_outputs(
    key: &SessionKey,
    state: Option<&Value>,
    tasks: &[SessionChatBackgroundTask],
    round: Option<&RoundProcessList>,
) -> Option<HashMap<String, PathBuf>> {
    if cfg!(not(unix)) {
        return None;
    }
    let pid = state?
        .get("childPid")
        .and_then(Value::as_i64)
        .filter(|pid| *pid > 0)?;
    let cache = open_outputs_cache();
    let previous = cache.lock().ok().and_then(|cache| {
        cache
            .get(key)
            .filter(|entry| {
                entry.pid == Some(pid) && entry.read_at.elapsed() < OPEN_OUTPUTS_RETAIN_FOR
            })
            .cloned()
    });
    if let Some(entry) = previous.as_ref().filter(|entry| entry.fresh_for(tasks)) {
        return Some(entry.paths.clone());
    }
    #[cfg(target_os = "linux")]
    let paths = match round {
        Some(round) => find_task_output_paths_in_round(pid, tasks, round, previous.as_ref())?,
        None => find_task_output_paths(pid),
    };
    #[cfg(not(target_os = "linux"))]
    let paths = {
        let _ = round;
        find_task_output_paths(pid)
    };
    cache_task_outputs(key, Some(pid), tasks, &paths);
    Some(paths)
}

// Client polls and the background check use the same cache. Both must record
// the tasks they checked so the next reader need not repeat the scan.
fn cache_task_outputs(
    key: &SessionKey,
    pid: Option<i64>,
    tasks: &[SessionChatBackgroundTask],
    paths: &HashMap<String, PathBuf>,
) {
    remember_task_folders(key, paths);
    let missing = tasks
        .iter()
        .filter(|task| task.kind != "monitor" && !paths.contains_key(&task.id))
        .map(|task| (task.id.clone(), task.started_at.clone()))
        .collect();
    if let Ok(mut cache) = open_outputs_cache().lock() {
        cache.retain(|_, entry| entry.read_at.elapsed() < OPEN_OUTPUTS_RETAIN_FOR);
        cache.insert(
            key.clone(),
            OpenOutputsEntry {
                read_at: Instant::now(),
                pid,
                paths: paths.clone(),
                missing,
            },
        );
    }
}

fn is_task_output(path: &Path, task_id: &str) -> bool {
    super::background_stop::task_id_from_output_path(path) == Some(task_id)
}

/// Maps each Claude task id currently held open by a descendant of `agent_pid` to its output file.
#[cfg(unix)]
fn find_task_output_paths(agent_pid: i64) -> HashMap<String, PathBuf> {
    task_output_paths_below(
        &super::background_stop::ProcessTree::read(&[agent_pid]),
        agent_pid,
    )
}

/// The files are read from each process as it is now, so a command that ended since the list was
/// made is not found.
#[cfg(unix)]
fn task_output_paths_below(
    tree: &super::background_stop::ProcessTree,
    agent_pid: i64,
) -> HashMap<String, PathBuf> {
    let mut paths = HashMap::new();
    for pid in tree.below(agent_pid, |_, _| true) {
        for path in crate::zmx::process_open_file_paths(pid) {
            if let Some(task_id) = super::background_stop::task_id_from_output_path(&path) {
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

/// A command may have started after another chat took the snapshot. Check a newly
/// missing task against a fresh list before reporting it ended. A failed scan
/// leaves the transcript authoritative.
#[cfg(target_os = "linux")]
fn find_task_output_paths_in_round(
    pid: i64,
    tasks: &[SessionChatBackgroundTask],
    round: &RoundProcessList,
    previous: Option<&OpenOutputsEntry>,
) -> Option<HashMap<String, PathBuf>> {
    let look = |refresh| {
        let (rows, fresh) = round.tree_rows_below(pid, refresh)?;
        let tree = super::background_stop::ProcessTree::from_rows(rows);
        Some((task_output_paths_below(&tree, pid), fresh))
    };
    let (paths, fresh) = look(false)?;
    if !fresh
        && tasks.iter().any(|task| {
            task.kind != "monitor"
                && !paths.contains_key(&task.id)
                && !previous.is_some_and(|entry| entry.already_missing(task))
        })
    {
        return Some(look(true)?.0);
    }
    Some(paths)
}

/// How long one session's map of open task output files is reused.
const OPEN_OUTPUTS_FRESH_FOR: Duration = Duration::from_secs(5);

// Keep the last set of missing IDs across normal five-second rounds. Paths
// still expire after five seconds, and a change of agent PID discards both.
const OPEN_OUTPUTS_RETAIN_FOR: Duration = Duration::from_secs(30);

/// The open task output files under the session's Claude, by task id.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// A background command that has printed nothing yet has no latest line, so every read of the chat's activity (each poll of each client) looked it up again: a question to the Native host or a `zmx list`, the process table, and the open files of every process under the agent. The files a task writes to do not change, so the map is kept for a few seconds per session; the line itself is still read from the file each time.
fn open_task_outputs(
    home: &Path,
    project_id: &str,
    session_id: &str,
    session: &Value,
    tasks: &[SessionChatBackgroundTask],
) -> HashMap<String, PathBuf> {
    let key = (project_id.to_string(), session_id.to_string());
    if let Some(entry) = open_outputs_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).cloned())
    {
        if entry.fresh_for(tasks) {
            return entry.paths;
        }
    }
    let pid = agent_pid_for_session(home, project_id, session_id, session);
    let paths = pid.map(find_task_output_paths).unwrap_or_default();
    cache_task_outputs(&key, pid, tasks, &paths);
    paths
}

type SessionKey = (String, String);

/// How many sessions' task folders are remembered before the oldest knowledge is dropped.
const TASK_FOLDER_SESSIONS: usize = 512;

/// The folders each session's agent keeps its task output files in, as the kernel named them: the
/// folders of the files its processes held open. A transcript's path is only read inside one.
fn task_folders() -> &'static Mutex<HashMap<SessionKey, Vec<PathBuf>>> {
    static FOLDERS: OnceLock<Mutex<HashMap<SessionKey, Vec<PathBuf>>>> = OnceLock::new();
    FOLDERS.get_or_init(Mutex::default)
}

fn remember_task_folders(key: &SessionKey, open_paths: &HashMap<String, PathBuf>) {
    let Ok(mut folders) = task_folders().lock() else {
        return;
    };
    for folder in open_paths.values().filter_map(|path| path.parent()) {
        if folders.len() >= TASK_FOLDER_SESSIONS && !folders.contains_key(key) {
            folders.clear();
        }
        let known = folders.entry(key.clone()).or_default();
        if !known.iter().any(|at| at == folder) {
            known.push(folder.to_path_buf());
        }
    }
}

fn known_task_folders(key: &SessionKey) -> Vec<PathBuf> {
    task_folders()
        .lock()
        .ok()
        .and_then(|folders| folders.get(key).cloned())
        .unwrap_or_default()
}

/// The file the transcript names for `task`, when it is the task's own output file inside one of
/// `folders`: the path to open, through the folder's real location so that a link on the way
/// cannot lead elsewhere.
fn confined_transcript_path(
    task: &SessionChatBackgroundTask,
    folders: &[PathBuf],
) -> Option<PathBuf> {
    let path = Path::new(task.output_file.as_deref()?);
    if folders.is_empty() || !path.is_absolute() || !is_task_output(path, &task.id) {
        return None;
    }
    let folder = std::fs::canonicalize(path.parent()?).ok()?;
    folders
        .contains(&folder)
        .then(|| folder.join(path.file_name().unwrap_or_default()))
}

/// Fills the `latest_activity` line of each running Claude background task that has none, from
/// the task's `…/tasks/<task_id>.output` file.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// The file read is always one inside the agent's own tasks folder: the path its processes hold open, or the transcript's path when it is in a folder those processes were seen to use. The transcript's path is tried first because it costs no look at the process table once the folder is known; a task with no line yet, or a folder not seen before, asks the kernel (a few seconds apart at most, `open_task_outputs`). Windows has no such list of open files, so there the transcript's path is read as before, when it is the task's own file name and a regular file.
pub(crate) fn enrich_claude_tasks_latest_activity(
    tasks: &mut [SessionChatBackgroundTask],
    home: &Path,
    project_id: &str,
    session_id: &str,
    session: &Value,
) {
    let missing = |tasks: &[SessionChatBackgroundTask]| {
        tasks.iter().any(|task| task.latest_activity.is_none())
    };
    if !missing(tasks) {
        return;
    }
    #[cfg(not(unix))]
    {
        let _ = (home, project_id, session_id, session);
        for task in tasks
            .iter_mut()
            .filter(|task| task.latest_activity.is_none())
        {
            if let Some(path) = task.output_file.clone() {
                task.latest_activity = read_task_latest_activity(Path::new(&path), &task.id);
            }
        }
    }
    #[cfg(unix)]
    {
        let key = (project_id.to_string(), session_id.to_string());
        let read_confined = |tasks: &mut [SessionChatBackgroundTask], folders: &[PathBuf]| {
            for task in tasks
                .iter_mut()
                .filter(|task| task.latest_activity.is_none())
            {
                if let Some(path) = confined_transcript_path(task, folders) {
                    task.latest_activity = read_task_latest_activity(&path, &task.id);
                }
            }
        };
        let folders = known_task_folders(&key);
        read_confined(tasks, &folders);
        if !missing(tasks) {
            return;
        }
        let open_paths = open_task_outputs(home, project_id, session_id, session, tasks);
        for task in tasks
            .iter_mut()
            .filter(|task| task.latest_activity.is_none())
        {
            if let Some(path) = open_paths.get(&task.id) {
                task.latest_activity = read_task_latest_activity(path, &task.id);
            }
        }
        let now_known = known_task_folders(&key);
        if now_known != folders {
            read_confined(tasks, &now_known);
        }
    }
}

#[cfg(all(test, unix))]
mod native_job_tests {
    use super::*;

    fn task(id: &str) -> SessionChatBackgroundTask {
        SessionChatBackgroundTask {
            id: id.to_string(),
            kind: "shell",
            title: "Build".to_string(),
            command: None,
            started_at: "2026-12-24T07:19:37.000Z".to_string(),
            latest_activity: None,
            output_file: None,
        }
    }

    /// A job's end can go unrecorded in the transcript, so its processes decide.
    #[test]
    fn a_listed_job_runs_only_while_a_process_holds_its_output() {
        let folder = tempfile::tempdir().expect("folder");
        let tasks = folder.path().join("tasks");
        std::fs::create_dir(&tasks).expect("tasks");
        let output = File::create(tasks.join("bqueued1.output")).expect("output");
        let mut job = std::process::Command::new("sleep")
            .arg("30")
            .stdout(output)
            .spawn()
            .expect("job");
        let own = i64::from(std::process::id());
        let listed = [task("bqueued1")];
        assert!(any_job_runs(&listed, Some(&find_task_output_paths(own))));
        job.kill().expect("kill");
        job.wait().expect("wait");
        assert!(!any_job_runs(&listed, Some(&find_task_output_paths(own))));
        // Nothing can be told about its processes: it is not called finished.
        assert!(any_job_runs(&listed, None));
        // A watch has no output file to hold.
        let watch = SessionChatBackgroundTask {
            kind: "monitor",
            ..task("mwatch1")
        };
        assert!(any_job_runs(&[watch], Some(&HashMap::new())));
    }

    /// The chats of one round share one process list, and what they say is as new as with a list
    /// for each: a command that ended is gone, one that just started is there.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_round_reads_the_process_list_once_and_still_sees_what_changed() {
        let folder = tempfile::tempdir().expect("folder");
        let tasks = folder.path().join("tasks");
        std::fs::create_dir(&tasks).expect("tasks");
        let start = |id: &str| {
            std::process::Command::new("sleep")
                .arg("30")
                .stdout(File::create(tasks.join(format!("{id}.output"))).expect("output"))
                .spawn()
                .expect("job")
        };
        let own = i64::from(std::process::id());
        let chat = |name: &str| ("round-test".to_string(), name.to_string());
        let state = serde_json::json!({"childPid": own});
        let check = |name: &str, tasks: &[SessionChatBackgroundTask], round: &RoundProcessList| {
            native_job_outputs(&chat(name), Some(&state), tasks, Some(round)).expect("outputs")
        };
        let expire = |name: &str| {
            open_outputs_cache()
                .lock()
                .unwrap()
                .get_mut(&chat(name))
                .unwrap()
                .read_at -= OPEN_OUTPUTS_FRESH_FOR;
        };
        let (mut first, mut second) = (start("bround1"), start("bround2"));
        let listed = [task("bround1"), task("bround2")];
        let round = RoundProcessList::default();
        for name in ["a", "b", "c"] {
            let found = check(name, &listed, &round);
            assert!(found.contains_key("bround1") && found.contains_key("bround2"));
        }
        assert_eq!(round.reads.get(), 1);

        // Ended after the list was made: gone on the next check, and only the first look reads again.
        first.kill().expect("kill");
        first.wait().expect("wait");
        for _ in 0..3 {
            expire("a");
            let found = check("a", &listed, &round);
            assert!(!found.contains_key("bround1") && found.contains_key("bround2"));
        }
        assert_eq!(round.reads.get(), 2);

        // Started after the list was made: found, not taken for ended.
        let mut third = start("bround3");
        let listed = [task("bround1"), task("bround2"), task("bround3")];
        let found = check("a", &listed, &round);
        assert!(found.contains_key("bround3"));
        assert_eq!(round.reads.get(), 3);

        // The next round makes its own list, and what is known to have ended costs none.
        let next = RoundProcessList::default();
        for _ in 0..2 {
            expire("a");
            let found = check("a", &listed, &next);
            assert!(!found.contains_key("bround1") && found.contains_key("bround3"));
        }
        assert_eq!(next.reads.get(), 1);

        // A client poll saw the ended command. The next background check can
        // reuse that result, but a new launch using the same ID needs a scan.
        let poll = chat("poll");
        cache_task_outputs(&poll, Some(own), &listed, &find_task_output_paths(own));
        let after_poll = RoundProcessList::default();
        assert!(!check("poll", &listed, &after_poll).contains_key("bround1"));
        assert_eq!(after_poll.reads.get(), 0);
        let mut restarted = start("bround1");
        let mut relaunched = task("bround1");
        relaunched.started_at = "2026-12-24T07:20:00.000Z".to_string();
        assert!(check("poll", &[relaunched], &next).contains_key("bround1"));
        assert_eq!(next.reads.get(), 2);

        for job in [&mut second, &mut third, &mut restarted] {
            job.kill().expect("kill");
            job.wait().expect("wait");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_that_left_the_tree_no_longer_counts_even_with_its_output_open() {
        let folder = tempfile::tempdir().expect("folder");
        let tasks = folder.path().join("tasks");
        std::fs::create_dir(&tasks).expect("tasks");
        let output = tasks
            .canonicalize()
            .expect("real folder")
            .join("bround4.output");
        // The pipe keeps cat alive after the shell exits, until this test drops it.
        let mut shell = std::process::Command::new("sh")
            .args(["-c", r#"cat > "$0"; :"#])
            .arg(&output)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("shell");
        let _pipe = shell.stdin.take().expect("pipe");
        let root = i64::from(shell.id());
        let started = Instant::now();
        while !find_task_output_paths(root).contains_key("bround4") {
            assert!(started.elapsed() < Duration::from_secs(5), "not started");
            std::thread::sleep(Duration::from_millis(20));
        }
        let round = RoundProcessList::default();
        let listed = [task("bround4")];
        let check = || find_task_output_paths_in_round(root, &listed, &round, None).expect("scan");
        assert!(check().contains_key("bround4"));
        let (rows, _) = round.tree_rows_below(root, false).expect("tree");
        let child = rows
            .iter()
            .find(|row| row.ppid() == root)
            .expect("cat")
            .pid();
        shell.kill().expect("kill");
        shell.wait().expect("wait");
        assert!(crate::zmx::process_open_file_paths(child).contains(&output));
        assert!(!check().contains_key("bround4"));
    }
}
