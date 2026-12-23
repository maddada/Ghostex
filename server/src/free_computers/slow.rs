//! Work agents started on a computer that is set to Only when I'm away keeps running when its
//! user comes back, at low priority: their own programs get the processor first. It goes back to
//! normal when they leave. Sessions the user started themselves are never touched.
//!
//! CDXC:FreeComputers 2026-12-23 DECISION:
//! User, on what happens to running work when they come back: "It keeps going at low priority. Your apps get the processor first. Its memory stays in use." New work stops either way.
//! CDXC:FreeComputers 2026-12-23 WHY:
//! Linux uses a systemd scope's CPU weight, not `nice`: an ordinary user may raise a program's nice value but never lower it again, so work slowed that way would stay slow after the user left. Without a systemd user manager nothing is slowed. The terminal host (zmx) itself is left alone so typing in the chat stays quick.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::presence::Use;
use super::rules::{ComputerRules, Rule};
use crate::domain::DomainRepository;
use crate::server::AppState;

/// On a session another computer's agent started here: that computer's server id. The gate that
/// lets the create in writes it (server/route_http/dispatch.rs), never the caller.
pub(crate) const STARTED_FROM_COMPUTER_KEY: &str = "startedFromComputer";

#[derive(Default)]
pub(super) struct Slowed {
    /// The sessions slowed now, by zmx name.
    names: HashSet<String>,
    /// The first pass restores what an earlier gxserver slowed before it stopped.
    checked: bool,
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
        if !slow && self.checked && self.names.is_empty() {
            return;
        }
        let work = started_by_agents(state, rules);
        let wanted: HashSet<&String> = if slow {
            work.iter().collect()
        } else {
            HashSet::new()
        };
        let restore: Vec<String> = if self.checked {
            self.names
                .iter()
                .filter(|name| !wanted.contains(name))
                .cloned()
                .collect()
        } else {
            work.iter()
                .filter(|name| !wanted.contains(name))
                .cloned()
                .collect()
        };
        self.checked = true;
        if wanted.is_empty() && restore.is_empty() {
            return;
        }
        let trees = trees();
        for name in &restore {
            os::normal(name, trees.get(name).map(Vec::as_slice).unwrap_or_default());
            self.names.remove(name);
        }
        for name in wanted {
            let Some(pids) = trees.get(name).filter(|pids| !pids.is_empty()) else {
                continue;
            };
            if os::slow(name, pids) {
                self.names.insert(name.clone());
            }
        }
    }
}

/// The zmx names of running sessions agents started here under the Only when I'm away rule.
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
    DomainRepository::new(&db, own)
        .running_sessions()
        .unwrap_or_default()
        .iter()
        .filter(|session| {
            let setting = |key: &str| session.pointer(&format!("/runtimeSettings/{key}"));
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

/// Every process below each zmx session's host, by session name.
fn trees() -> HashMap<String, Vec<u32>> {
    let processes = os::processes();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, parent, _) in &processes {
        children.entry(*parent).or_default().push(*pid);
    }
    processes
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
            (name, found)
        })
        .collect()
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
fn ps() -> Vec<(u32, u32, String)> {
    std::process::Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,args="])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|output| {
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
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
mod os {
    use std::process::{Command, Stdio};

    pub(super) fn processes() -> Vec<(u32, u32, String)> {
        super::ps()
    }

    fn unit(name: &str) -> String {
        let name: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        format!("ghostex-work-{name}.scope")
    }

    fn quiet(program: &str, args: &[String]) -> bool {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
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
    pub(super) fn slow(name: &str, pids: &[u32]) -> bool {
        let unit = unit(name);
        let group = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/cgroup"));
        let outside: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|pid| group(*pid).is_ok_and(|group| !group.contains(&unit)))
            .collect();
        if !outside.is_empty() {
            let list = |pids: &[u32]| -> Vec<String> {
                std::iter::once(pids.len().to_string())
                    .chain(pids.iter().map(u32::to_string))
                    .collect()
            };
            if outside.len() < pids.len() {
                let mut args = vec![unit.clone(), String::new()];
                args.extend(list(&outside));
                manager("AttachProcessesToUnit", "ssau", args);
            } else {
                let mut args: Vec<String> = [
                    unit.as_str(),
                    "fail",
                    "3",
                    "Description",
                    "s",
                    "Ghostex agent work",
                    "CollectMode",
                    "s",
                    "inactive-or-failed",
                    "PIDs",
                    "au",
                ]
                .map(str::to_string)
                .to_vec();
                args.extend(list(&outside));
                args.push("0".to_string());
                if !manager("StartTransientUnit", "ssa(sv)a(sa(sv))", args) {
                    return false;
                }
                // The unit starts a moment after the call answers.
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        weigh(&unit, 10)
    }

    pub(super) fn normal(name: &str, _pids: &[u32]) {
        let unit = unit(name);
        let exists = Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", &unit])
            .stdin(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if exists {
            weigh(&unit, 100);
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    /// `PRIO_DARWIN_PROCESS` and `PRIO_DARWIN_BG` of <sys/resource.h>: what `taskpolicy -b -p`
    /// sets. The background state goes away again with 0, and children inherit it.
    const DARWIN_PROCESS: i32 = 4;
    const DARWIN_BACKGROUND: i32 = 0x1000;

    pub(super) fn processes() -> Vec<(u32, u32, String)> {
        super::ps()
    }

    fn set(pids: &[u32], value: i32) -> bool {
        let mut any = false;
        for pid in pids {
            any |= unsafe { libc::setpriority(DARWIN_PROCESS, *pid, value) } == 0;
        }
        any
    }

    pub(super) fn slow(_name: &str, pids: &[u32]) -> bool {
        set(pids, DARWIN_BACKGROUND)
    }

    pub(super) fn normal(_name: &str, pids: &[u32]) {
        set(pids, 0);
    }
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        PROCESS_SET_INFORMATION,
    };

    pub(super) fn processes() -> Vec<(u32, u32, String)> {
        crate::resources::platform::sample_processes()
            .into_iter()
            .map(|process| (process.pid, process.ppid, process.command))
            .collect()
    }

    fn set(pids: &[u32], class: u32) -> bool {
        let mut any = false;
        for pid in pids {
            unsafe {
                let process = OpenProcess(PROCESS_SET_INFORMATION, 0, *pid);
                if !process.is_null() {
                    any |= SetPriorityClass(process, class) != 0;
                    CloseHandle(process);
                }
            }
        }
        any
    }

    pub(super) fn slow(_name: &str, pids: &[u32]) -> bool {
        set(pids, BELOW_NORMAL_PRIORITY_CLASS)
    }

    pub(super) fn normal(_name: &str, pids: &[u32]) {
        set(pids, NORMAL_PRIORITY_CLASS);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod os {
    pub(super) fn processes() -> Vec<(u32, u32, String)> {
        Vec::new()
    }
    pub(super) fn slow(_name: &str, _pids: &[u32]) -> bool {
        false
    }
    pub(super) fn normal(_name: &str, _pids: &[u32]) {}
}
