//! Ending the processes of a session's background commands.
//!
//! CDXC:SessionDetails 2026-11-29 WHY:
//! Review of GitHub #824. The stop used to send SIGTERM to whatever a second and third `ps` listed and answer "stopped" without looking: a command that ignores SIGTERM kept running under a row that said Stopping for good, a pid could have gone to another process between the list and the signal, and Ghostex's own processes had no protection if a command had started them (`cargo xtask start` from a background shell holds the app as its child until the start exits). Now one process list is read; every target's parent is checked against it and its start time kept; right before each signal the pid must still be that same process (the start time, since a target's parent changes to init as soon as the shell above it ends) and must not be one of Ghostex's own; SIGKILL follows for what is still there two seconds later; and the answer names the commands that ended and the ones still running.
//! SEE-ALSO: server/src/session_details/http.rs (the answer's `stoppedCount` and `stillRunningCount`), packages/gx-chat-core/src/extras/session_details/settle.rs (what the chat says).

#![cfg_attr(not(unix), allow(unused_imports, dead_code))]

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long a command gets to end after SIGTERM before SIGKILL.
const TERM_GRACE: Duration = Duration::from_secs(2);
/// How long the kernel gets to take a process away after SIGKILL.
const KILL_GRACE: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(50);

/// The names Ghostex's own long-running programs are started under: the server, the app and its
/// page helpers. Every macOS helper (`Ghostex Helper (GPU)`) lives in a folder whose path's first
/// word ends in `Ghostex` too.
const GHOSTEX_PROGRAMS: &[&str] = &[
    "gxserver",
    "Ghostex",
    "ghostex-gpui",
    "ghostex-gpui-cef-helper",
];

/// The command-line tools inside the installed app that a background command may well be running
/// (`ghostex web`, `zmx history`): never Ghostex itself, so a stop ends them like any other program.
const GHOSTEX_TOOLS: &[&str] = &["ghostex", "gx", "zmx", "tailcat"];

/// Which of the asked background commands ended and which are still running, by task id.
#[derive(Debug, Default)]
pub(super) struct StopOutcome {
    pub(super) stopped: Vec<String>,
    pub(super) still_running: Vec<String>,
}

/// The session's `…/tasks/<task id>.output` file name, as the kernel names an open file. Linux
/// adds ` (deleted)` once the file is unlinked while the command still writes to it.
pub(super) fn task_id_from_output_path(path: &Path) -> Option<&str> {
    if path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        != Some("tasks")
    {
        return None;
    }
    let file_name = path.file_name().and_then(|name| name.to_str())?;
    let file_name = file_name.strip_suffix(" (deleted)").unwrap_or(file_name);
    let stem = file_name.strip_suffix(".output")?;
    (!stem.is_empty()
        && stem
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
    .then_some(stem)
}

/// The processes at and below one agent, from one read of the process table.
#[cfg(unix)]
pub(super) struct ProcessTree {
    /// Parent and command line by pid.
    rows: HashMap<i64, (i64, String)>,
    children: HashMap<i64, Vec<i64>>,
}

#[cfg(unix)]
impl ProcessTree {
    pub(super) fn read(root: i64) -> Self {
        let mut rows = HashMap::new();
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        for row in crate::zmx::process_tree_rows_below(root) {
            if row.pid() != root {
                children.entry(row.ppid()).or_default().push(row.pid());
            }
            rows.insert(row.pid(), (row.ppid(), row.command().to_string()));
        }
        Self { rows, children }
    }

    pub(super) fn contains(&self, pid: i64) -> bool {
        self.rows.contains_key(&pid)
    }

    fn parent(&self, pid: i64) -> Option<i64> {
        self.rows.get(&pid).map(|(parent, _)| *parent)
    }

    fn command(&self, pid: i64) -> &str {
        self.rows
            .get(&pid)
            .map_or("", |(_, command)| command.as_str())
    }

    /// The processes below `root`, nearest first. `skip` names the ones the walk neither lists nor
    /// goes below.
    pub(super) fn below(&self, root: i64, skip: impl Fn(i64, &str) -> bool) -> Vec<i64> {
        let mut found = Vec::new();
        let mut seen = HashSet::from([root]);
        let mut queue = VecDeque::from([root]);
        while let Some(pid) = queue.pop_front() {
            for child in self.children.get(&pid).into_iter().flatten() {
                if seen.insert(*child) && !skip(*child, self.command(*child)) {
                    found.push(*child);
                    queue.push_back(*child);
                }
            }
        }
        found
    }
}

/// Ghostex's own processes, which a stop never signals and never looks below: this gxserver and
/// the app that started it by pid, and any gxserver, Ghostex app, page helper or zmx daemon by the
/// name it was started under, wherever it sits. Everything below one of them (every other
/// session's agent, when the app itself hangs under a command) is left alone with it.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// The program is told by the first word of its command line, not by its executable file: `ghostex` is a link to the gxserver file (CDXC:Release 2026-10-23 in server/src/main.rs), so by file every `ghostex web` a command runs would read as gxserver and never be stopped.
#[cfg(unix)]
struct GhostexProcesses {
    own: i64,
    parent: i64,
    /// The installed app's folder (`/opt/ghostex`, `Ghostex.app`) when this gxserver runs from one.
    app_root: Option<String>,
}

#[cfg(unix)]
impl GhostexProcesses {
    fn new() -> Self {
        let app_root = std::env::current_exe().ok().and_then(|exe| {
            // macOS: the app bundle this gxserver is inside.
            if let Some(bundle) = exe.ancestors().find(|folder| {
                folder
                    .extension()
                    .is_some_and(|extension| extension == "app")
            }) {
                return bundle.to_str().map(str::to_string);
            }
            // Linux: `<app>/gxserver/bin/gxserver` beside `<app>/Ghostex`.
            let root = exe.parent()?.parent()?.parent()?;
            root.join("Ghostex")
                .is_file()
                .then(|| root.to_str().map(str::to_string))
                .flatten()
        });
        Self {
            own: i64::from(std::process::id()),
            parent: i64::from(std::os::unix::process::parent_id()),
            app_root,
        }
    }

    fn includes(&self, pid: i64, command: &str) -> bool {
        if pid <= 1 || pid == self.own || pid == self.parent {
            return true;
        }
        if crate::zmx::process_identity::zmx_daemon_session_name(command).is_some() {
            return true;
        }
        let name = command
            .split_whitespace()
            .next()
            .map(Path::new)
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if GHOSTEX_PROGRAMS.contains(&name) {
            return true;
        }
        // Anything else started from inside the installed app, its command-line tools aside.
        !GHOSTEX_TOOLS.contains(&name)
            && self
                .app_root
                .as_deref()
                .and_then(|root| command.strip_prefix(root))
                .is_some_and(|rest| rest.starts_with('/'))
    }
}

/// `pid`'s parent and a value that stays the same for as long as `pid` is the same process (its
/// start time); `None` once it is gone or only a zombie is left.
#[cfg(target_os = "linux")]
fn parent_and_start(pid: i64) -> Option<(i64, (u64, u64))> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm can hold spaces and parentheses; the state is the first field after the last `)`.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let state = fields.next()?;
    let parent = fields.next()?.parse::<i64>().ok()?;
    // Field 22, the start time in clock ticks since boot: 17 more fields after the parent.
    let start = fields.nth(17)?.parse::<u64>().ok()?;
    (!matches!(state, "Z" | "X")).then_some((parent, (start, 0)))
}

#[cfg(target_os = "macos")]
fn parent_and_start(pid: i64) -> Option<(i64, (u64, u64))> {
    crate::zmx::process_table_macos::process_parent_and_start(pid)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn parent_and_start(_pid: i64) -> Option<(i64, (u64, u64))> {
    None
}

/// The command line `pid` runs right now.
#[cfg(target_os = "linux")]
fn command_now(pid: i64) -> Option<String> {
    let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(
        bytes
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(String::from_utf8_lossy)
            .collect::<Vec<_>>()
            .join(" "),
    )
}

#[cfg(target_os = "macos")]
fn command_now(pid: i64) -> Option<String> {
    crate::zmx::process_table_macos::process_command(pid)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn command_now(_pid: i64) -> Option<String> {
    None
}

/// One process to end: the pid and the start time that proves it is still that process.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct Target {
    pid: i64,
    start: (u64, u64),
}

#[cfg(unix)]
impl Target {
    fn alive(self) -> bool {
        parent_and_start(self.pid).is_some_and(|(_, start)| start == self.start)
    }

    /// Sends `signal` when the pid is still this process and still none of Ghostex's own.
    fn signal(self, signal: libc::c_int, ghostex: &GhostexProcesses) {
        let Ok(pid) = i32::try_from(self.pid) else {
            return;
        };
        if pid <= 1 || !self.alive() {
            return;
        }
        // A shell may have replaced itself (`exec`) with one of Ghostex's programs since the list.
        match command_now(self.pid) {
            Some(command) if !ghostex.includes(self.pid, &command) => unsafe {
                libc::kill(pid, signal);
            },
            _ => {}
        }
    }
}

#[cfg(unix)]
fn wait_until_gone(targets: &[Target], grace: Duration) -> Vec<Target> {
    let deadline = Instant::now() + grace;
    loop {
        let left: Vec<Target> = targets
            .iter()
            .copied()
            .filter(|target| target.alive())
            .collect();
        if left.is_empty() || Instant::now() >= deadline {
            return left;
        }
        std::thread::sleep(POLL);
    }
}

/// Ends the background commands `wanted` (Claude task ids) running under `agent_pid`: each shell
/// that holds a wanted `…/tasks/<id>.output` open and everything it started. `Ok(None)` when no
/// process holds one, which is a command that already ended.
#[cfg(unix)]
pub(super) fn stop_background_tasks(
    agent_pid: i64,
    wanted: &HashSet<String>,
) -> Result<Option<StopOutcome>, String> {
    let ghostex = GhostexProcesses::new();
    let tree = ProcessTree::read(agent_pid);
    if !tree.contains(agent_pid) {
        return Err("The session's agent isn't running.".to_string());
    }
    let skip = |pid: i64, command: &str| ghostex.includes(pid, command);
    let mut holders: Vec<(String, i64)> = Vec::new();
    for pid in tree.below(agent_pid, skip) {
        for path in crate::zmx::process_open_file_paths(pid) {
            if let Some(id) = task_id_from_output_path(&path).filter(|id| wanted.contains(*id)) {
                if !holders
                    .iter()
                    .any(|(known, holder)| known == id && *holder == pid)
                {
                    holders.push((id.to_string(), pid));
                }
            }
        }
    }
    if holders.is_empty() {
        return Ok(None);
    }
    // The shell first so it cannot start anything new, then everything it started.
    let mut targets: Vec<Target> = Vec::new();
    let mut by_task: Vec<(String, Vec<i64>)> = Vec::new();
    for (id, holder) in holders {
        let mut pids = vec![holder];
        pids.extend(tree.below(holder, skip));
        for pid in &pids {
            if targets.iter().any(|target| target.pid == *pid) {
                continue;
            }
            // Still the process the list saw: the same parent, read with its start time.
            if let Some((parent, start)) = parent_and_start(*pid) {
                if tree.parent(*pid) == Some(parent) {
                    targets.push(Target { pid: *pid, start });
                }
            }
        }
        match by_task.iter_mut().find(|(known, _)| *known == id) {
            Some((_, known)) => known.extend(pids),
            None => by_task.push((id, pids)),
        }
    }
    for target in &targets {
        target.signal(libc::SIGTERM, &ghostex);
    }
    let left = wait_until_gone(&targets, TERM_GRACE);
    for target in &left {
        target.signal(libc::SIGKILL, &ghostex);
    }
    let left = wait_until_gone(&left, KILL_GRACE);
    let mut outcome = StopOutcome::default();
    for (id, pids) in by_task {
        if left.iter().any(|target| pids.contains(&target.pid)) {
            outcome.still_running.push(id);
        } else {
            outcome.stopped.push(id);
        }
    }
    Ok(Some(outcome))
}

#[cfg(not(unix))]
pub(super) fn stop_background_tasks(
    _agent_pid: i64,
    _wanted: &HashSet<String>,
) -> Result<Option<StopOutcome>, String> {
    Err("Stopping background work isn't available on Windows yet.".to_string())
}
