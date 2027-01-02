//! Work agents started on a computer that is set to Only when I'm away keeps running when its
//! user comes back, at low priority: their own programs get the processor first. It goes back to
//! normal when they leave, with everything it started meanwhile. Sessions the user started
//! themselves, coordinators, and agents the user wrote to are never slowed.
//!
//! CDXC:FreeComputers 2026-12-23 DECISION:
//! User, on what happens to running work when they come back: "It keeps going at low priority. Your apps get the processor first. Its memory stays in use." New work stops either way.
//! CDXC:FreeComputers 2026-12-23 WHY:
//! Linux uses a systemd scope's CPU weight, not `nice`: an ordinary user may raise a program's nice value but never lower it again, so work slowed that way would stay slow after the user left. Without a systemd user manager nothing is slowed. The terminal host (zmx) itself is left alone so typing in the chat stays quick.
//! CDXC:FreeComputers 2026-12-26 WHY:
//! Work leaves its session: an agent's background build outlives the shell that started it and then hangs below pid 1, still at the low priority it inherited. Restoring only what hangs below the session's host left it there for good, and so did a gxserver restart meanwhile (both seen on a MacBook on 2026-12-26). So on a Mac a session's processes are those of the host's coalition, which macOS keeps for every program the host's launchd job started, whatever its parent is; Linux's scope already holds them. What is slowed is written down (macOS) or asked from systemd (Linux), never taken from the sessions' saved state, which a restarted gxserver has not checked yet.
//! Windows slows nothing: its process list has no arguments, so no session's host is found.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::Value;

use super::presence::Use;
use super::rules::{ComputerRules, Rule};
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_chat_send::sender_mark::LAST_USER_MESSAGE_AT_KEY;

/// On a session another computer's agent started here: that computer's server id. The gate that
/// lets the create in writes it (server/route_http/dispatch.rs), never the caller.
pub(crate) const STARTED_FROM_COMPUTER_KEY: &str = "startedFromComputer";

const SLOWED_FILE: &str = "slowed-work.json";
/// How often the first pass is tried while systemd doesn't answer. A Linux without it never does.
const FIRST_PASSES: u8 = 20;

#[derive(Default)]
pub(super) struct Slowed {
    /// Every group of programs (`os::group`) that is slowed or may still be, and whether it was
    /// restored once already. It leaves after the second time, which is for what a busy build
    /// started during the first.
    groups: BTreeMap<String, bool>,
    /// The groups as last written down.
    written: Option<BTreeSet<String>>,
    /// The first pass takes over what an earlier gxserver slowed before it stopped.
    checked: bool,
    first_passes: u8,
}

impl Slowed {
    pub(super) fn tick(&mut self, state: &AppState, rules: &ComputerRules, using: Use) {
        // "Can't tell" changes nothing: work is neither slowed nor sped up on a guess.
        let slow = match using {
            Use::InUse => true,
            Use::Away => false,
            Use::NotSure if self.checked => return,
            Use::NotSure => false,
        };
        if !slow && self.checked && self.groups.is_empty() {
            return;
        }
        let file = state.paths.runtime_dir.join(SLOWED_FILE);
        let names = if slow {
            started_by_agents(state, rules)
        } else {
            Vec::new()
        };
        let trees = if self.checked && names.is_empty() {
            HashMap::new()
        } else {
            // Nothing changes while the processes can't be listed.
            let Some(trees) = trees() else {
                return;
            };
            trees
        };
        if !self.checked {
            os::free_this_server();
            let own = format!("{}-", state.metadata.server_id);
            let before = os::slowed_before(&own, &file, &trees);
            self.first_passes += 1;
            self.checked = before.is_some() || self.first_passes >= FIRST_PASSES;
            self.groups
                .extend(before.into_iter().flatten().map(|group| (group, false)));
        }
        let mut wanted: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for name in &names {
            let Some(tree) = trees.get(name).filter(|tree| !tree.pids.is_empty()) else {
                continue;
            };
            if let Some(group) = os::group(name, tree.host) {
                wanted.entry(group).or_default().extend(&tree.pids);
            }
        }
        // Before anything is slowed, so a gxserver that stops right after still leaves word.
        self.groups
            .extend(wanted.keys().map(|group| (group.clone(), false)));
        let written = self.write_down(&file);
        self.groups.retain(|group, restored_once| {
            if wanted.contains_key(group) {
                return true;
            }
            let restored = os::normal(group);
            let done = restored && *restored_once;
            *restored_once |= restored;
            !done
        });
        if written {
            for (group, pids) in wanted {
                os::slow(&group, &pids);
            }
        }
        self.write_down(&file);
    }

    fn write_down(&mut self, file: &Path) -> bool {
        let groups: BTreeSet<String> = self.groups.keys().cloned().collect();
        if self.written.as_ref() != Some(&groups) {
            if !os::write_down(&groups, file) {
                return false;
            }
            self.written = Some(groups);
        }
        true
    }
}

/// The zmx names of running sessions agents started here under the Only when I'm away rule, but
/// for coordinators and every agent the user has written to: those are the user's own chats.
fn started_by_agents(state: &AppState, rules: &ComputerRules) -> Vec<String> {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let own = state.metadata.server_id.as_str();
    let name = crate::connected_computers::this_computer_name();
    let away = |host: bool| rules.rule(own, &name, host) == Rule::WhenAway;
    let (from_here, from_elsewhere) = (away(true), away(false));
    if !from_here && !from_elsewhere {
        return Vec::new();
    }
    let threads = crate::coordinators::ThreadSessions::read(&db);
    DomainRepository::new(&db, own)
        .running_sessions()
        .unwrap_or_default()
        .iter()
        .filter(|session| {
            let setting = |key: &str| session.pointer(&format!("/runtimeSettings/{key}"));
            let text = |key: &str| session[key].as_str().unwrap_or_default().to_string();
            if setting(LAST_USER_MESSAGE_AT_KEY).is_some_and(|at| !at.is_null())
                || threads.is_coordinator(&(text("projectId"), text("sessionId")))
            {
                return false;
            }
            let elsewhere = setting(STARTED_FROM_COMPUTER_KEY).is_some()
                || crate::coordinators::remote_coordinator_of_session(session).is_some();
            let here = [
                crate::agents::codex_lean::COORDINATOR_THREAD_KEY,
                crate::agents::codex_lean::LEAD_WORKER_KEY,
            ]
            .iter()
            .any(|key| setting(key).and_then(Value::as_bool) == Some(true));
            (elsewhere && from_elsewhere) || (!elsewhere && here && from_here)
        })
        .filter_map(|session| crate::zmx::provider_zmx_session_name(session).ok())
        .collect()
}

struct Tree {
    host: u32,
    /// Every process below it.
    pids: Vec<u32>,
}

/// Each zmx session's host and the processes below it, by session name.
fn trees() -> Option<HashMap<String, Tree>> {
    let processes = os::processes()?;
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, parent, _) in &processes {
        children.entry(*parent).or_default().push(*pid);
    }
    let trees = processes
        .iter()
        .filter_map(|(pid, _, command)| Some((*pid, hosted_session(command)?)))
        .map(|(host, name)| {
            let mut found = Vec::new();
            let mut stack = children.get(&host).cloned().unwrap_or_default();
            while let Some(pid) = stack.pop() {
                if found.contains(&pid) {
                    continue;
                }
                found.push(pid);
                stack.extend(children.get(&pid).into_iter().flatten());
            }
            // A gxserver an agent started is the user's too.
            found.retain(|pid| *pid != std::process::id());
            (name, Tree { host, pids: found })
        })
        .collect();
    Some(trees)
}

/// `zmx run <name> …`: the host of session `<name>`.
fn hosted_session(command: &str) -> Option<String> {
    let mut words = command.split_whitespace();
    let program = words.next()?.trim_matches('"');
    let program = program.rsplit(['/', '\\']).next()?;
    (matches!(program, "zmx" | "zmx.exe" | "wmx" | "wmx.exe") && words.next() == Some("run"))
        .then(|| words.next().map(str::to_string))
        .flatten()
}

#[cfg(unix)]
fn ps() -> Option<Vec<(u32, u32, String)>> {
    let mut command = std::process::Command::new("ps");
    command.args(["-axww", "-o", "pid=,ppid=,args="]);
    let output = crate::platform::process::run_bounded(
        command,
        crate::platform::process::RunLimits {
            timeout: std::time::Duration::from_secs(5),
            stdin: None,
            stdout: crate::platform::process::Keep::Head(4 * 1024 * 1024),
            stderr: crate::platform::process::Keep::Head(0),
        },
    )
    .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let line = line.trim_start();
                let (pid, rest) = line.split_once(char::is_whitespace)?;
                let (parent, command) = rest.trim_start().split_once(char::is_whitespace)?;
                // Only the first words matter; a session's start script is thousands of lines.
                let command = command.chars().take(400).collect();
                Some((pid.parse().ok()?, parent.parse().ok()?, command))
            })
            .collect()
    })
}

#[cfg(target_os = "linux")]
mod os {
    use std::collections::{BTreeSet, HashMap};
    use std::path::Path;
    use std::process::Command;

    use super::Tree;

    const PREFIX: &str = "ghostex-work-";

    pub(super) fn processes() -> Option<Vec<(u32, u32, String)>> {
        super::ps()
    }

    fn unit(name: &str) -> String {
        let name: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        format!("{PREFIX}{name}.scope")
    }

    /// The scope, named after the session.
    pub(super) fn group(name: &str, _host: u32) -> Option<String> {
        Some(unit(name))
    }

    /// systemd itself knows which scopes there are.
    pub(super) fn write_down(_groups: &BTreeSet<String>, _file: &Path) -> bool {
        true
    }

    /// The scopes an earlier gxserver made, also those whose session is over: `own` begins the
    /// names of this gxserver's sessions.
    pub(super) fn slowed_before(
        own: &str,
        _file: &Path,
        _trees: &HashMap<String, Tree>,
    ) -> Option<Vec<String>> {
        let pattern = format!("{}*", unit(own).trim_end_matches(".scope"));
        let mut command = Command::new("systemctl");
        command
            .args(["--user", "list-units", "--type=scope", "--state=active"])
            .args(["--plain", "--no-legend", "--no-pager", &pattern]);
        let output = crate::platform::process::run_bounded(
            command,
            crate::platform::process::RunLimits {
                timeout: std::time::Duration::from_secs(5),
                stdin: None,
                stdout: crate::platform::process::Keep::Head(512 * 1024),
                stderr: crate::platform::process::Keep::Head(0),
            },
        )
        .ok()?;
        output.status.success().then(|| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| line.split_whitespace().next())
                .map(str::to_string)
                .collect()
        })
    }

    /// A gxserver an agent of slowed work started sits in that work's scope, and so would every
    /// session it starts, the user's own too.
    pub(super) fn free_this_server() {
        let pid = std::process::id();
        if std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|group| group.contains(PREFIX)) {
            scope(&format!("ghostex-server-{pid}.scope"), "Ghostex", &[pid]);
        }
    }

    fn list(pids: &[u32]) -> Vec<String> {
        std::iter::once(pids.len().to_string())
            .chain(pids.iter().map(u32::to_string))
            .collect()
    }

    /// Starts a scope that holds these processes.
    fn scope(unit: &str, description: &str, pids: &[u32]) -> bool {
        let mut args: Vec<String> = [
            unit,
            "fail",
            "3",
            "Description",
            "s",
            description,
            "CollectMode",
            "s",
            "inactive-or-failed",
            "PIDs",
            "au",
        ]
        .map(str::to_string)
        .to_vec();
        args.extend(list(pids));
        args.push("0".to_string());
        manager("StartTransientUnit", "ssa(sv)a(sa(sv))", args)
    }

    fn quiet(program: &str, args: &[String]) -> bool {
        let mut command = Command::new(program);
        command.args(args);
        crate::platform::process::run_bounded(
            command,
            crate::platform::process::RunLimits {
                timeout: std::time::Duration::from_secs(5),
                stdin: None,
                stdout: crate::platform::process::Keep::Head(0),
                stderr: crate::platform::process::Keep::Head(0),
            },
        )
        .is_ok_and(|output| output.status.success())
    }

    fn manager(method: &str, signature: &str, args: Vec<String>) -> bool {
        let mut all: Vec<String> = [
            "--user",
            "call",
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
            method,
            signature,
        ]
        .map(str::to_string)
        .to_vec();
        all.extend(args);
        quiet("busctl", &all)
    }

    fn weigh(unit: &str, weight: u32) -> bool {
        quiet(
            "systemctl",
            &[
                "--user".into(),
                "set-property".into(),
                "--runtime".into(),
                unit.into(),
                format!("CPUWeight={weight}"),
                format!("IOWeight={weight}"),
            ],
        )
    }

    /// Puts the processes in a scope of their own (new ones they start follow) and gives it a
    /// small share of the processor when others want it.
    pub(super) fn slow(unit: &str, pids: &[u32]) {
        let group = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/cgroup"));
        let outside: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|pid| group(*pid).is_ok_and(|group| !group.contains(unit)))
            .collect();
        if !outside.is_empty() {
            if outside.len() < pids.len() {
                let mut args = vec![unit.to_string(), String::new()];
                args.extend(list(&outside));
                manager("AttachProcessesToUnit", "ssau", args);
            } else {
                if !scope(unit, "Ghostex agent work", &outside) {
                    return;
                }
                // The unit starts a moment after the call answers.
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        weigh(unit, 10);
    }

    /// False when it has to be tried again.
    pub(super) fn normal(unit: &str) -> bool {
        let mut command = Command::new("systemctl");
        command.args(["--user", "is-active", "--quiet", unit]);
        let state = crate::platform::process::run_bounded(
            command,
            crate::platform::process::RunLimits {
                timeout: std::time::Duration::from_secs(5),
                stdin: None,
                stdout: crate::platform::process::Keep::Head(0),
                stderr: crate::platform::process::Keep::Head(0),
            },
        )
        .ok()
        .and_then(|output| output.status.code());
        match state {
            Some(0) => weigh(unit, 100),
            // It ended, or systemd doesn't know it.
            Some(3 | 4) => true,
            _ => false,
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::collections::{BTreeSet, HashMap, HashSet};
    use std::path::Path;

    use serde_json::{json, Value};

    use super::Tree;
    use crate::computer_startup::boot_mark::{self, BootMark};

    /// `PRIO_DARWIN_PROCESS` and `PRIO_DARWIN_BG` of <sys/resource.h>: what `taskpolicy -b -p`
    /// sets. The background state goes away again with 0, and children inherit it. What one
    /// process sets on another is kept apart from what a program asks for itself, so 0 never
    /// speeds up a program that chose to run in the background.
    const DARWIN_PROCESS: i32 = 4;
    const DARWIN_BACKGROUND: i32 = 0x1000;
    /// `PROC_PIDCOALITIONINFO` of <sys/proc_info.h>: two ids (the first is the one that counts)
    /// and three reserved numbers.
    const COALITION_INFO: i32 = 20;
    /// A build starts programs while it is being restored; what is new gets another look.
    const PASSES: usize = 5;

    pub(super) fn processes() -> Option<Vec<(u32, u32, String)>> {
        super::ps()
    }

    fn coalition(pid: u32) -> Option<u64> {
        let mut info = [0u64; 5];
        let size = std::mem::size_of_val(&info) as i32;
        let read = unsafe {
            libc::proc_pidinfo(
                pid as i32,
                COALITION_INFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            )
        };
        (read == size && info[0] != 0).then_some(info[0])
    }

    fn members(id: u64) -> Vec<u32> {
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        let mut pids = vec![0i32; usize::try_from(count).unwrap_or(0) + 256];
        let size = std::mem::size_of_val(pids.as_slice()) as i32;
        let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
        pids.truncate(usize::try_from(count).unwrap_or(0));
        pids.into_iter()
            .filter_map(|pid| u32::try_from(pid).ok())
            .filter(|pid| *pid > 1 && coalition(*pid) == Some(id))
            .collect()
    }

    /// The coalition of the session's host.
    pub(super) fn group(_name: &str, host: u32) -> Option<String> {
        coalition(host).map(|id| id.to_string())
    }

    /// Coalitions are counted from every boot anew.
    pub(super) fn write_down(groups: &BTreeSet<String>, file: &Path) -> bool {
        let text = json!({ "boot": boot_mark::current(), "coalitions": groups }).to_string();
        crate::agent_folder_trust::files::write_atomically(file, &text).is_ok()
    }

    /// What an earlier gxserver wrote down, and every session still running, for one that wrote
    /// nothing down.
    pub(super) fn slowed_before(
        own: &str,
        file: &Path,
        trees: &HashMap<String, Tree>,
    ) -> Option<Vec<String>> {
        let saved = std::fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .filter(|saved| {
                let before = serde_json::from_value::<BootMark>(saved["boot"].clone());
                before.is_ok_and(|before| {
                    boot_mark::current().and_then(|now| now.restarted_since(&before)) == Some(false)
                })
            });
        let running = trees
            .iter()
            .filter(|(name, _)| name.starts_with(own))
            .filter_map(|(name, tree)| group(name, tree.host));
        let before = saved
            .iter()
            .filter_map(|saved| saved["coalitions"].as_array())
            .flatten()
            .filter_map(|group| Some(group.as_str()?.to_string()));
        Some(before.chain(running).collect())
    }

    /// Only another process can take back what a gxserver inherited from slowed work that
    /// started it. The sessions' hosts are launchd's and inherit nothing.
    pub(super) fn free_this_server() {
        let _ = std::process::Command::new("/usr/sbin/taskpolicy")
            .args(["-B", "-p", &std::process::id().to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    fn set(pid: u32, value: i32) {
        unsafe { libc::setpriority(DARWIN_PROCESS, pid, value) };
    }

    pub(super) fn slow(_group: &str, pids: &[u32]) {
        for pid in pids {
            set(*pid, DARWIN_BACKGROUND);
        }
    }

    /// Always done: only a program of another user, or one that just ended, refuses.
    pub(super) fn normal(group: &str) -> bool {
        let Ok(id) = group.parse() else {
            return true;
        };
        let mut seen = HashSet::new();
        for _ in 0..PASSES {
            let mut new = false;
            for pid in members(id) {
                new |= seen.insert(pid);
                set(pid, 0);
            }
            if !new {
                break;
            }
        }
        true
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod os {
    use std::collections::{BTreeSet, HashMap};
    use std::path::Path;

    use super::Tree;

    pub(super) fn processes() -> Option<Vec<(u32, u32, String)>> {
        Some(Vec::new())
    }
    pub(super) fn group(_name: &str, _host: u32) -> Option<String> {
        None
    }
    pub(super) fn write_down(_groups: &BTreeSet<String>, _file: &Path) -> bool {
        true
    }
    pub(super) fn slowed_before(
        _own: &str,
        _file: &Path,
        _trees: &HashMap<String, Tree>,
    ) -> Option<Vec<String>> {
        Some(Vec::new())
    }
    pub(super) fn free_this_server() {}
    pub(super) fn slow(_group: &str, _pids: &[u32]) {}
    pub(super) fn normal(_group: &str) -> bool {
        true
    }
}
