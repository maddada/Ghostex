//! Ending the processes of a session's background commands.
//!
//! CDXC:SessionDetails 2026-11-29 WHY:
//! Reviews of GitHub #824. The stop used to send SIGTERM to whatever a second and third `ps` listed and answer "stopped" without looking: a command that ignores SIGTERM kept running under a row that said Stopping for good, a pid could have gone to another process between the list and the signal, Ghostex's own processes had no protection if a command had started them (`cargo xtask start` from a background shell holds the app as its child until the start exits), and whatever the command started between the list and the signal lived on under an answer that said stopped (a shell that starts a child every 2 ms left 12 behind). So the stop works in this order. The command's shell is the process below the agent whose own output (descriptor 1 or 2) is the task's file, never one that merely has the file open (a `tail -f` of it in another command). The shell and everything below it are stopped in place (SIGSTOP) and the process list is read again until a read made after all of them had stopped shows nothing new: a stopped process starts nothing, so the set is whole. Then SIGTERM and SIGCONT, two seconds, and the same again with SIGKILL for what is left. Before every signal the pid must still be that same process (its start time, since a process's parent changes to init as soon as the shell above it ends) and none of Ghostex's own. Nothing is ever left stopped: whatever is still there at the end is resumed. The answer names the commands that ended and the ones still running, and a command counts as still running while anything it started is: a process the stop could not end, one it would not touch because it is named like one of Ghostex's programs, or one it never saw that still writes to the command's file (it left the command's shell with `setsid` or a second fork, which takes it out of the list below the agent). The last two are told apart in the answer (`left_running`), because pressing Stop again does nothing more for them. A process list as long as it can get (4096 rows) may be missing processes, so every command of that stop counts as still running.
//! What a command starts while it ends itself after SIGTERM (a `trap` that runs a cleanup) and leaves behind is not followed: its parent is gone by then, and it is the command's own way of ending. It is not signalled, but it is counted while it still writes to the command's file half a second after the rest is gone.
//! SEE-ALSO: server/src/session_details/http.rs (which commands are asked for, and the answer's `stoppedCount`, `stillRunningCount` and `cannotStopCount`), packages/gx-chat-core/src/extras/session_details/settle.rs (what the chat says).

#![cfg_attr(not(unix), allow(unused_imports, dead_code))]

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long a command gets to end after SIGTERM before SIGKILL.
const TERM_GRACE: Duration = Duration::from_secs(2);
/// How long the kernel gets to take a process away after SIGKILL.
const KILL_GRACE: Duration = Duration::from_millis(500);
/// How long a process the stop does not signal gets to end by itself (a command's own cleanup)
/// before the command counts as still running for it.
const WRITER_GRACE: Duration = Duration::from_millis(500);
/// How long newly found processes get to come to a stop after SIGSTOP before the list is read again.
const STOP_GRACE: Duration = Duration::from_millis(250);
/// How many times the list is read again for processes started before their parent had stopped.
const FREEZE_ROUNDS: usize = 8;
const POLL: Duration = Duration::from_millis(50);
const STOP_POLL: Duration = Duration::from_millis(2);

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

/// Which of the asked background commands ended and which are still running, by task id. Each
/// command is in one list.
#[derive(Debug, Default)]
pub(super) struct StopOutcome {
    pub(super) stopped: Vec<String>,
    /// Still there after SIGKILL, or the process list was too long to be sure: a second stop may
    /// end it.
    pub(super) still_running: Vec<String>,
    /// Still running in a process a stop never ends: one named like Ghostex's own programs, or one
    /// that left the command's shell and still writes to its file. A second stop does no more.
    pub(super) left_running: Vec<String>,
    /// Listed as running, but no process on this computer writes to the command's file: it ended
    /// without Claude writing so (CDXC:SessionDetails 2026-11-29 at `mark_ended` in
    /// session_chat_claude_background.rs).
    pub(super) ended: Vec<String>,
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

/// The processes at and below some roots, from one read of the process table.
#[cfg(unix)]
pub(super) struct ProcessTree {
    /// Parent and command line by pid.
    rows: HashMap<i64, (i64, String)>,
    children: HashMap<i64, Vec<i64>>,
    /// The list was as long as it can get, so processes may be missing from it.
    capped: bool,
}

#[cfg(unix)]
impl ProcessTree {
    pub(super) fn read(roots: &[i64]) -> Self {
        let mut rows = HashMap::new();
        let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
        let listed = crate::zmx::process_tree_rows_below(roots);
        let capped = listed.len() >= crate::zmx::process_tree_rows_limit();
        for row in listed {
            children.entry(row.ppid()).or_default().push(row.pid());
            rows.insert(row.pid(), (row.ppid(), row.command().to_string()));
        }
        Self {
            rows,
            children,
            capped,
        }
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

    /// The processes below `root`, nearest first. `enter` says for each whether the walk lists it
    /// and goes below it.
    pub(super) fn below(&self, root: i64, mut enter: impl FnMut(i64, &str) -> bool) -> Vec<i64> {
        let mut found = Vec::new();
        let mut seen = HashSet::from([root]);
        let mut queue = VecDeque::from([root]);
        while let Some(pid) = queue.pop_front() {
            for child in self.children.get(&pid).into_iter().flatten() {
                if seen.insert(*child) && enter(*child, self.command(*child)) {
                    found.push(*child);
                    queue.push_back(*child);
                }
            }
        }
        found
    }
}

/// What a process is to a stop.
#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Any other program: the stop ends it.
    Ordinary,
    /// This gxserver, the app that started it, or a program of the installed app this gxserver
    /// runs from: never signalled, never looked below, and no part of any command.
    Ghostex,
    /// Named like one of Ghostex's programs but not from this install (a development build a
    /// command runs, or a program that took the name): never signalled either, since a name is
    /// all there is to go by, but the command that started it counts as still running.
    Lookalike,
}

/// Tells Ghostex's own processes from a command's.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// The program is told by the first word of its command line, not by its executable file: `ghostex` is a link to the gxserver file (CDXC:Release 2026-10-23 in server/src/main.rs), so by file every `ghostex web` a command runs would read as gxserver and never be stopped. A process named like Ghostex's but outside this install is left alone all the same and reported: answering "stopped" while a development gxserver a command started lives on was the dishonest half of the first version. A program started from inside the installed app's folder (its command-line tools aside) is skipped on purpose and not reported either, whatever started it: it is the user's own Ghostex, which a command such as `cargo xtask start` holds as its child, and the command is over once its own processes are.
#[cfg(unix)]
struct GhostexProcesses {
    own: i64,
    parent: i64,
    /// The installed app's folder (`/opt/ghostex`, `Ghostex.app`) when this gxserver runs from one.
    app_root: Option<String>,
}

#[cfg(unix)]
fn program_name(command: &str) -> &str {
    command
        .split_whitespace()
        .next()
        .map(Path::new)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or_default()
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

    fn standing(&self, pid: i64, command: &str) -> Standing {
        if pid <= 1 || pid == self.own || pid == self.parent {
            return Standing::Ghostex;
        }
        let daemon = crate::zmx::process_identity::zmx_daemon_session_name(command).is_some();
        // Started from inside the installed app: the path after the app's folder names the
        // program, also when the folder's own path holds a space.
        if let Some(inside) = self
            .app_root
            .as_deref()
            .and_then(|root| command.strip_prefix(root))
            .filter(|rest| rest.starts_with('/'))
        {
            return if !daemon && GHOSTEX_TOOLS.contains(&program_name(inside)) {
                Standing::Ordinary
            } else {
                Standing::Ghostex
            };
        }
        if daemon || GHOSTEX_PROGRAMS.contains(&program_name(command)) {
            Standing::Lookalike
        } else {
            Standing::Ordinary
        }
    }

    /// Whether `pid` is one of Ghostex's own processes or runs below one (what this gxserver or
    /// the app started), read from the kernel now.
    fn owns(&self, pid: i64) -> bool {
        let mut at = pid;
        for _ in 0..64 {
            if at <= 1 {
                return false;
            }
            let command = command_now(at).unwrap_or_default();
            if self.standing(at, &command) == Standing::Ghostex {
                return true;
            }
            match facts(at) {
                Some(facts) => at = facts.parent,
                None => return false,
            }
        }
        false
    }
}

/// What the kernel says about a process right now.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct Facts {
    parent: i64,
    /// Stays the same for as long as the pid is the same process (its start time).
    start: (u64, u64),
    /// Stopped by SIGSTOP: it runs nothing and starts nothing until SIGCONT.
    stopped: bool,
}

/// `None` once `pid` is gone or only a zombie is left.
#[cfg(target_os = "linux")]
fn facts(pid: i64) -> Option<Facts> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm can hold spaces and parentheses; the state is the first field after the last `)`.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let state = fields.next()?;
    let parent = fields.next()?.parse::<i64>().ok()?;
    // Field 22, the start time in clock ticks since boot: 17 more fields after the parent.
    let start = fields.nth(17)?.parse::<u64>().ok()?;
    (!matches!(state, "Z" | "X")).then_some(Facts {
        parent,
        start: (start, 0),
        stopped: matches!(state, "T" | "t"),
    })
}

#[cfg(target_os = "macos")]
fn facts(pid: i64) -> Option<Facts> {
    let (parent, start, stopped) =
        crate::zmx::process_table_macos::process_parent_start_stopped(pid)?;
    Some(Facts {
        parent,
        start,
        stopped,
    })
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn facts(_pid: i64) -> Option<Facts> {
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

/// One process of a command: the pid, the start time that proves it is still that process, and
/// the command's shell it was found under (`holder`).
#[cfg(unix)]
#[derive(Clone, Copy)]
struct Target {
    pid: i64,
    start: (u64, u64),
    holder: i64,
}

#[cfg(unix)]
impl Target {
    fn facts(self) -> Option<Facts> {
        facts(self.pid).filter(|facts| facts.start == self.start)
    }

    fn alive(self) -> bool {
        self.facts().is_some()
    }

    /// Alive and not stopped yet.
    fn running(self) -> bool {
        self.facts().is_some_and(|facts| !facts.stopped)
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
            Some(command) if ghostex.standing(self.pid, &command) == Standing::Ordinary => unsafe {
                libc::kill(pid, signal);
            },
            _ => {}
        }
    }

    /// Lets the process run again. SIGCONT does nothing to a process that is not stopped, so this
    /// one signal asks nothing about what the process is: nothing a stop touched stays stopped.
    fn resume(self) {
        if let Ok(pid) = i32::try_from(self.pid) {
            if pid > 1 && self.alive() {
                unsafe {
                    libc::kill(pid, libc::SIGCONT);
                }
            }
        }
    }
}

/// Every process a stop has stopped in place, resumed when the stop is over however it ends.
#[cfg(unix)]
#[derive(Default)]
struct Frozen {
    targets: Vec<Target>,
    /// Processes found below a command that the stop does not touch for their name, with the
    /// start time that tells whether each is still there.
    lookalikes: Vec<Target>,
    /// A process list read for this stop was as long as it can get: processes may have been missed.
    capped: bool,
}

#[cfg(unix)]
impl Drop for Frozen {
    fn drop(&mut self) {
        self.resume_all();
    }
}

#[cfg(unix)]
impl Frozen {
    fn knows(&self, pid: i64) -> bool {
        self.targets.iter().any(|target| target.pid == pid)
    }

    /// Stops `seeds` in place, then everything below every process it holds that is still there,
    /// reading the process list again until a read made after all of them had stopped shows
    /// nothing new.
    fn freeze(&mut self, seeds: Vec<Target>, ghostex: &GhostexProcesses) {
        let mut fresh = seeds;
        for _ in 0..FREEZE_ROUNDS {
            // Recorded first, so nothing is ever stopped that the end of the stop would not resume.
            for target in fresh.drain(..) {
                if !self.knows(target.pid) {
                    self.targets.push(target);
                }
                target.signal(libc::SIGSTOP, ghostex);
            }
            let deadline = Instant::now() + STOP_GRACE;
            while self.targets.iter().any(|target| target.running()) && Instant::now() < deadline {
                std::thread::sleep(STOP_POLL);
            }
            let live: Vec<Target> = self
                .targets
                .iter()
                .copied()
                .filter(|target| target.alive())
                .collect();
            let roots: Vec<i64> = live.iter().map(|target| target.pid).collect();
            let tree = ProcessTree::read(&roots);
            self.capped |= tree.capped;
            for above in live {
                let mut lookalikes = Vec::new();
                let below = tree.below(above.pid, |pid, command| {
                    match ghostex.standing(pid, command) {
                        Standing::Ordinary => true,
                        Standing::Ghostex => false,
                        Standing::Lookalike => {
                            lookalikes.push(pid);
                            false
                        }
                    }
                });
                for pid in below {
                    if self.knows(pid) || fresh.iter().any(|target| target.pid == pid) {
                        continue;
                    }
                    // Still the process the list saw: the same parent, read with its start time.
                    if let Some(facts) =
                        facts(pid).filter(|facts| tree.parent(pid) == Some(facts.parent))
                    {
                        fresh.push(Target {
                            pid,
                            start: facts.start,
                            holder: above.holder,
                        });
                    }
                }
                for pid in lookalikes {
                    if self.lookalikes.iter().any(|known| known.pid == pid) {
                        continue;
                    }
                    if let Some(facts) = facts(pid) {
                        self.lookalikes.push(Target {
                            pid,
                            start: facts.start,
                            holder: above.holder,
                        });
                    }
                }
            }
            if fresh.is_empty() {
                return;
            }
        }
        // Still finding more after every round: they are ended with the rest, not stopped first.
        for target in fresh {
            if !self.knows(target.pid) {
                self.targets.push(target);
            }
        }
    }

    fn signal_all(&self, signal: libc::c_int, ghostex: &GhostexProcesses) {
        for target in &self.targets {
            target.signal(signal, ghostex);
        }
    }

    fn resume_all(&self) {
        for target in &self.targets {
            target.resume();
        }
    }

    /// Waits until every process is gone or `grace` is over.
    fn wait_until_gone(&self, grace: Duration) -> Vec<Target> {
        let deadline = Instant::now() + grace;
        loop {
            let left: Vec<Target> = self
                .targets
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
}

/// The tasks of `files` (a task id and the folder its output file is in) that a process outside
/// `known` still writes to: its own output, descriptor 1 or 2, is the task's file. Ghostex's own
/// processes and what they started are left out. Only this user's processes answer, since the
/// kernel shows nobody else's descriptors. Nothing is signalled.
#[cfg(unix)]
fn tasks_still_written_to(
    files: &[(String, std::path::PathBuf)],
    known: &[Target],
    ghostex: &GhostexProcesses,
) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for pid in crate::zmx::all_process_ids() {
        if pid <= 1 || known.iter().any(|target| target.pid == pid) {
            continue;
        }
        let written: Vec<&String> = crate::zmx::process_identity::process_output_file_paths(pid)
            .iter()
            .filter_map(|path| {
                let id = task_id_from_output_path(path)?;
                files
                    .iter()
                    .find(|(known, folder)| known == id && path.parent() == Some(folder))
                    .map(|(id, _)| id)
            })
            .filter(|id| !ids.contains(id))
            .collect();
        // A zombie holds no file; the check stays for a pid that ended since its files were read.
        if written.is_empty() || facts(pid).is_none() || ghostex.owns(pid) {
            continue;
        }
        for id in written {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
    }
    ids
}

/// The tasks of `ids` that some process on this computer still writes to: its own output,
/// descriptor 1 or 2, is a `…/tasks/<id>.output`. Any process counts, Ghostex's own too, since this
/// only decides whether a command still runs. Only this user's processes answer, since the kernel
/// shows nobody else's descriptors, and a Claude background command runs as the user.
#[cfg(unix)]
fn tasks_written_anywhere(ids: &[String]) -> HashSet<String> {
    let mut written = HashSet::new();
    if ids.is_empty() {
        return written;
    }
    for pid in crate::zmx::all_process_ids() {
        if pid <= 1 {
            continue;
        }
        for path in crate::zmx::process_identity::process_output_file_paths(pid) {
            if let Some(id) = task_id_from_output_path(&path) {
                if let Some(id) = ids.iter().find(|known| *known == id) {
                    written.insert(id.clone());
                }
            }
        }
        if written.len() == ids.len() {
            break;
        }
    }
    written
}

/// Ends the background commands `wanted` (Claude task ids) running under `agent_pid`: each shell
/// whose own output is a wanted `…/tasks/<id>.output` and everything it started. A wanted command
/// no process below the agent writes to is `ended` when no process anywhere writes to its file,
/// and left running when one does (it left the agent's process tree, so the stop cannot reach it).
#[cfg(unix)]
pub(super) fn stop_background_tasks(
    agent_pid: i64,
    wanted: &HashSet<String>,
) -> Result<StopOutcome, String> {
    let ghostex = GhostexProcesses::new();
    let tree = ProcessTree::read(&[agent_pid]);
    if !tree.contains(agent_pid) {
        return Ok(without_agent(wanted));
    }
    // Each wanted task's id and the folder its output file is in, as the kernel names it.
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    let mut task_of = |pid: i64| -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for path in crate::zmx::process_identity::process_output_file_paths(pid) {
            if let Some(id) = task_id_from_output_path(&path).filter(|id| wanted.contains(*id)) {
                if !ids.iter().any(|known| known == id) {
                    ids.push(id.to_string());
                }
                if let Some(folder) = path.parent() {
                    if !files.iter().any(|(known, at)| known == id && at == folder) {
                        files.push((id.to_string(), folder.to_path_buf()));
                    }
                }
            }
        }
        ids
    };
    // The commands' shells, by task id, and the commands whose shell the stop does not touch.
    let mut holders: Vec<(String, i64)> = Vec::new();
    let mut untouched: Vec<String> = Vec::new();
    let mut lookalikes: Vec<i64> = Vec::new();
    let below_agent = tree.below(agent_pid, |pid, command| {
        match ghostex.standing(pid, command) {
            Standing::Ordinary => true,
            Standing::Ghostex => false,
            Standing::Lookalike => {
                lookalikes.push(pid);
                false
            }
        }
    });
    for pid in below_agent {
        holders.extend(task_of(pid).into_iter().map(|id| (id, pid)));
    }
    for pid in lookalikes {
        untouched.extend(task_of(pid));
    }
    // The commands nothing below the agent writes to, decided once nothing is left running.
    let mut missing: Vec<String> = wanted
        .iter()
        .filter(|id| !holders.iter().any(|(known, _)| known == *id) && !untouched.contains(id))
        .cloned()
        .collect();
    missing.sort();
    if holders.is_empty() && untouched.is_empty() {
        let mut outcome = StopOutcome::default();
        settle_missing(&mut outcome, missing);
        return Ok(outcome);
    }
    let mut seeds: Vec<Target> = Vec::new();
    for (_, holder) in &holders {
        if seeds.iter().any(|target| target.pid == *holder) {
            continue;
        }
        // Still the process the list saw: the same parent, read with its start time.
        if let Some(facts) =
            facts(*holder).filter(|facts| tree.parent(*holder) == Some(facts.parent))
        {
            seeds.push(Target {
                pid: *holder,
                start: facts.start,
                holder: *holder,
            });
        }
    }
    let mut frozen = Frozen::default();
    frozen.capped = tree.capped;
    frozen.freeze(seeds, &ghostex);
    // SIGTERM waits on a stopped process until SIGCONT lets it run.
    frozen.signal_all(libc::SIGTERM, &ghostex);
    frozen.resume_all();
    let left = frozen.wait_until_gone(TERM_GRACE);
    if !left.is_empty() {
        // What is left may have started more in those two seconds.
        frozen.freeze(left, &ghostex);
        frozen.signal_all(libc::SIGKILL, &ghostex);
    }
    let left = frozen.wait_until_gone(KILL_GRACE);
    let lookalikes_left: Vec<Target> = frozen
        .lookalikes
        .iter()
        .copied()
        .filter(|target| target.alive())
        .collect();
    // What the stop never signalled and still writes to a command's file: a process that left the
    // command's shell, or one the lists missed. A command's own cleanup gets a moment to end.
    let deadline = Instant::now() + WRITER_GRACE;
    let written = loop {
        let written = tasks_still_written_to(&files, &frozen.targets, &ghostex);
        if written.is_empty() || Instant::now() >= deadline {
            break written;
        }
        std::thread::sleep(POLL);
    };
    let mut outcome = StopOutcome::default();
    let mut ids: Vec<&String> = Vec::new();
    for id in holders.iter().map(|(id, _)| id).chain(&untouched) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    for id in ids {
        let under_command = |target: &Target| {
            holders
                .iter()
                .any(|(known, holder)| known == id && *holder == target.holder)
        };
        if untouched.contains(id)
            || written.contains(id)
            || lookalikes_left.iter().any(under_command)
        {
            outcome.left_running.push(id.clone());
        } else if frozen.capped || left.iter().any(under_command) {
            outcome.still_running.push(id.clone());
        } else {
            outcome.stopped.push(id.clone());
        }
    }
    settle_missing(&mut outcome, missing);
    Ok(outcome)
}

/// A normal exit leaves independent services alone. A Stop or deadline also ends
/// children the runner took in, even if they left its session.
#[cfg(unix)]
#[derive(Clone, Copy)]
pub(crate) enum KeptEnd<'a> {
    Finished,
    Stopped,
    Lost { pid: u32, birth: &'a str },
}

/// Take a fresh reading of a kept command. A PID from the listing is only a candidate:
/// check session membership again after obtaining the start time used for every signal.
#[cfg(unix)]
fn command_targets(ending: KeptEnd<'_>, ghostex: &GhostexProcesses) -> Vec<Target> {
    let leader = match ending {
        KeptEnd::Lost { pid, .. } => pid,
        KeptEnd::Finished | KeptEnd::Stopped => std::process::id(),
    };
    let id = i64::from(leader);
    let include_children = matches!(ending, KeptEnd::Stopped);
    let in_session = |pid: i64| {
        // SAFETY: getsid only asks the kernel for this process's session.
        i32::try_from(pid).is_ok_and(|pid| pid > 1 && i64::from(unsafe { libc::getsid(pid) }) == id)
    };
    let mut candidates: HashSet<i64> = crate::zmx::all_process_ids()
        .into_iter()
        .filter(|pid| in_session(*pid))
        .collect();
    if include_children {
        // A child may have started a separate session. Frozen follows its descendants.
        let tree = ProcessTree::read(&[id]);
        candidates.extend(tree.children.get(&id).into_iter().flatten().copied());
    }
    let targets = candidates
        .into_iter()
        .filter_map(|pid| {
            let info = facts(pid)?;
            if !(in_session(pid) || include_children && info.parent == id) {
                return None;
            }
            (ghostex.standing(pid, &command_now(pid)?) == Standing::Ordinary).then_some(Target {
                pid,
                start: info.start,
                holder: pid,
            })
        })
        .collect();
    // Once the runner has gone its session remains its own while any member survives.
    // A new process with its PID means that session has gone too.
    if let KeptEnd::Lost { birth, .. } = ending {
        if crate::platform::process_start::start_identity(leader)
            .is_some_and(|current| current != birth)
        {
            return Vec::new();
        }
    }
    targets
}

/// Ends the command and what it spawned, including children a TERM handler leaves behind.
#[cfg(unix)]
pub(crate) fn end_kept_processes(ending: KeptEnd<'_>, grace: Duration) {
    let ghostex = GhostexProcesses::new();
    let seeds = command_targets(ending, &ghostex);
    if seeds.is_empty() {
        return;
    }
    let mut frozen = Frozen::default();
    frozen.freeze(seeds, &ghostex);
    frozen.signal_all(libc::SIGTERM, &ghostex);
    frozen.resume_all();
    let mut left = frozen.wait_until_gone(grace);
    left.extend(command_targets(ending, &ghostex));
    if !left.is_empty() {
        let mut remaining = Frozen::default();
        remaining.freeze(left, &ghostex);
        remaining.signal_all(libc::SIGKILL, &ghostex);
        remaining.wait_until_gone(KILL_GRACE);
    }
}

/// The asked commands when the session's agent is not running: none of them can be stopped, and
/// each one has ended unless a process still writes to its file.
#[cfg(unix)]
pub(super) fn without_agent(wanted: &HashSet<String>) -> StopOutcome {
    let mut missing: Vec<String> = wanted.iter().cloned().collect();
    missing.sort();
    let mut outcome = StopOutcome::default();
    settle_missing(&mut outcome, missing);
    outcome
}

/// Sorts the asked commands no process below the agent writes to: still running when a process
/// elsewhere writes to the command's file (it left the agent's tree with `setsid` or a second fork,
/// so a stop cannot reach it), ended when none does.
#[cfg(unix)]
fn settle_missing(outcome: &mut StopOutcome, missing: Vec<String>) {
    let written = tasks_written_anywhere(&missing);
    for id in missing {
        if written.contains(&id) {
            outcome.left_running.push(id);
        } else {
            outcome.ended.push(id);
        }
    }
}

#[cfg(not(unix))]
pub(super) fn without_agent(_wanted: &HashSet<String>) -> StopOutcome {
    StopOutcome::default()
}

#[cfg(not(unix))]
pub(super) fn stop_background_tasks(
    _agent_pid: i64,
    _wanted: &HashSet<String>,
) -> Result<StopOutcome, String> {
    Err("Stopping background work isn't available on Windows yet.".to_string())
}
