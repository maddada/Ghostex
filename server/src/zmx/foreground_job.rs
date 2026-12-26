//! What a session's terminal runs in its foreground: only a shell (its prompt), or a command
//! started there. The agent-gone idle write reads it last, so an agent the process scan does not
//! recognise (started through a wrapper it has no name for) keeps its working state.

#[cfg(unix)]
use super::*;

/// Shells, by the name their command line starts with (a login shell's leading `-` dropped).
#[cfg(unix)]
const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ksh", "mksh", "tcsh", "csh", "nu", "pwsh", "login",
];

#[cfg(unix)]
fn is_shell_command(command: &str) -> bool {
    let program = command.split_whitespace().next().unwrap_or_default();
    let name = program.rsplit('/').next().unwrap_or(program);
    SHELLS.contains(&name.trim_start_matches('-'))
}

/*
CDXC:SessionStatus 2026-11-11 FIX:
User (Q2274, on GitHub PR #551): "cover agents started through a wrapper Ghostex does not recognise". The idle write for a killed agent (session_chat_agent_gone_activity.rs) trusted the process scan, which only knows agents by their names (or a wrapper that names one), so an agent run through anything else, with a shell prompt left on screen, was set idle while it worked, until its next hook set it back. The terminal knows better: while a command runs it is the terminal's foreground process group, and at the prompt the shell is. So the write now also needs the foreground to be shells only; anything else in front (a wrapper, a script, an agent under another name) keeps the working state. A read that fails says nothing, and the write goes on as before.
*/
/// `Some(true)` when the session's terminal runs something other than a shell in its foreground,
/// `Some(false)` when only shells are in front (the prompt), `None` when it can't be read
/// (Windows, a session zmx does not list, a process table that does not answer).
pub(crate) fn zmx_session_runs_foreground_command(zmx_name: &str) -> Option<bool> {
    #[cfg(unix)]
    {
        let commands = foreground_commands(zmx_name)?;
        Some(
            commands
                .iter()
                .any(|(_, command)| !is_shell_command(command)),
        )
    }
    #[cfg(not(unix))]
    {
        let _ = zmx_name;
        None
    }
}

/// The words a program goes by: its file name without the folder, a Python's version digits and
/// an npm package's scope and version dropped (`/usr/bin/python3.12` → `python`,
/// `@sourcegraph/amp@latest` → `amp`).
#[cfg(unix)]
fn program_name(word: &str) -> String {
    let word = word.trim_matches(|ch| ch == '\'' || ch == '"');
    let name = word.rsplit('/').next().unwrap_or(word);
    let name = match name.rfind('@') {
        Some(at) if at > 0 => &name[..at],
        _ => name,
    };
    if name.starts_with("python") {
        return name
            .trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '.')
            .to_string();
    }
    name.to_string()
}

/// Programs that run the program named after them (a script, a package), so the one after them
/// is what a command runs.
#[cfg(unix)]
const RUNNERS: &[&str] = &[
    "env", "exec", "command", "nohup", "node", "bun", "deno", "python", "ruby", "perl", "npx",
    "bunx", "pnpx", "uvx", "sh", "bash", "zsh", "fish", "dash", "ksh",
];

/// What a command line runs: its first word that is not a variable assignment, a flag or a runner
/// (`FOO=1 npx -y @scope/amp --x` → `amp`, `node /usr/lib/amp/cli.js` → `cli.js`,
/// `python3 -u ./agent.py` → `agent.py`). `None` for a runner alone (a shell at its prompt).
#[cfg(unix)]
pub(crate) fn command_program(command: &str) -> Option<String> {
    let mut after_runner = false;
    for word in command.split_whitespace() {
        let bare = word.trim_matches(|ch| ch == '\'' || ch == '"');
        if bare.is_empty() || (!after_runner && bare.contains('=') && !bare.starts_with('-')) {
            continue;
        }
        if bare.starts_with('-') {
            if after_runner {
                continue;
            }
            // A login shell's `-bash` is its runner name.
            let name = program_name(bare.trim_start_matches('-'));
            if RUNNERS.contains(&name.as_str()) {
                after_runner = true;
            }
            continue;
        }
        let name = program_name(bare);
        if RUNNERS.contains(&name.as_str()) {
            after_runner = true;
            continue;
        }
        return Some(name);
    }
    None
}

/// Whether a running process is `program`: what its command line runs is that program, or one
/// of the two is named after the other (`kiro-cli-chat` for `kiro-cli`, `gemini` for the package
/// `gemini-cli`), or its first word is (a process that renamed itself). A runner alone (`node`,
/// a shell) never counts.
#[cfg(unix)]
fn process_runs(process_command: &str, program: &str) -> bool {
    let after = |longer: &str, shorter: &str| {
        longer
            .strip_prefix(shorter)
            .is_some_and(|rest| rest.starts_with(['-', '_', '.']))
    };
    let named = |name: &str| {
        !RUNNERS.contains(&name)
            && (name == program || after(name, program) || after(program, name))
    };
    command_program(process_command).is_some_and(|name| named(&name))
        || process_command
            .split_whitespace()
            .next()
            .is_some_and(|first| named(&program_name(first.trim_start_matches('-'))))
}

/// The variable an agent's own run starts with (zmx/scripts.rs `build_zmx_run_command`, and
/// zsh_startup.rs, which takes it away even when the agent is interrupted): every process of that
/// run inherits it, whatever it is named, and a program the user starts later at the prompt does
/// not.
pub(crate) const AGENT_LAUNCH_MARK: &str = "GHOSTEX_SESSION_AGENT";

/// How long the agent's program must have been running before a GBot chat types into it, so an
/// agent that gives up a few seconds after it starts (not signed in, no network) does not leave
/// the message to the shell.
#[cfg(unix)]
const AGENT_SETTLED_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// What holds a session's terminal, for a send to an agent whose input box Ghostex can't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentFront {
    /// The agent's own program, running long enough to be reading.
    Ready,
    /// The agent's own program, started moments ago.
    Starting,
    /// Another program the session's shell runs (`sleep`, `ssh`, an installer).
    OtherProgram,
    /// Only the session's shell, at its prompt.
    ShellOnly,
}

/*
CDXC:SessionChat 2026-11-30 WHY:
GBots on every agent (PR #918 reviews): a GBot chat's send to an agent whose input box Ghostex can't read typed the message whenever anything but a shell at its prompt held the terminal, so `sleep`, `ssh`, `sudo -s` or an agent's own sign-in check that then gave up took it, and the shell ran it when that program ended. A shell's command line can't say whether it is at its prompt either (fish starts as `fish -l -i -C <init>`). Matching the program's name alone missed agents started through a launcher script or a tool that replaces itself with the agent (`mise exec --`, `nix run`), so they never got a message. So the agent is what the session's own launch started, marked by `AGENT_LAUNCH_MARK` in its environment, or, when the user started it again by hand, a program named as the session's command names it (`command_program`); the session's own shell is told apart by its process id, never its arguments (`foreground_commands`); and a program started moments ago waits `AGENT_SETTLED_AFTER`. Only GBot chats use this (session_chat_send/guarded_write.rs); other chats type as before.
*/
/// What holds the session's terminal, judged against the command the session runs its agent
/// with; `None` when it can't be read.
pub(crate) fn zmx_session_agent_front(zmx_name: &str, agent_command: &str) -> Option<AgentFront> {
    #[cfg(unix)]
    {
        let processes = foreground_commands(zmx_name)?;
        if processes.is_empty() {
            return Some(AgentFront::ShellOnly);
        }
        let program = command_program(agent_command);
        let ages: Vec<std::time::Duration> = processes
            .iter()
            .filter(|(pid, command)| {
                launched_by_session(*pid)
                    || program
                        .as_deref()
                        .is_some_and(|program| process_runs(command, program))
            })
            .map(|(pid, _)| process_age(*pid).unwrap_or_default())
            .collect();
        Some(match ages.iter().max() {
            None => AgentFront::OtherProgram,
            Some(age) if *age >= AGENT_SETTLED_AFTER => AgentFront::Ready,
            Some(_) => AgentFront::Starting,
        })
    }
    #[cfg(not(unix))]
    {
        let _ = (zmx_name, agent_command);
        None
    }
}

/// Whether `pid` belongs to the agent's own run (it started with `AGENT_LAUNCH_MARK`).
#[cfg(unix)]
fn launched_by_session(pid: i64) -> bool {
    #[cfg(target_os = "macos")]
    let value = super::process_table_macos::process_environment_value(pid, AGENT_LAUNCH_MARK);
    #[cfg(not(target_os = "macos"))]
    let value = std::fs::read(format!("/proc/{pid}/environ"))
        .ok()
        .and_then(|environment| {
            let entry = format!("{AGENT_LAUNCH_MARK}=");
            environment
                .split(|byte| *byte == 0)
                .find_map(|item| item.strip_prefix(entry.as_bytes()))
                .map(|value| String::from_utf8_lossy(value).into_owned())
        });
    value.as_deref() == Some("1")
}

/// How long `pid` has been running.
#[cfg(unix)]
fn process_age(pid: i64) -> Option<std::time::Duration> {
    #[cfg(target_os = "macos")]
    {
        let (seconds, micros) = super::process_table_macos::process_start_time(pid)?;
        let started = std::time::UNIX_EPOCH
            + std::time::Duration::from_secs(seconds)
            + std::time::Duration::from_micros(micros);
        std::time::SystemTime::now().duration_since(started).ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        // `/proc/<pid>/stat` field 22 is the start in clock ticks after boot; /proc/uptime is now.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = &stat[stat.rfind(')')? + 1..];
        let started_ticks = rest.split_whitespace().nth(19)?.parse::<f64>().ok()?;
        // SAFETY: sysconf only reads a configuration value.
        let ticks_per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if ticks_per_second <= 0 {
            return None;
        }
        let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
        let uptime = uptime.split_whitespace().next()?.parse::<f64>().ok()?;
        let age = uptime - started_ticks / ticks_per_second as f64;
        Some(std::time::Duration::from_secs_f64(age.max(0.0)))
    }
}

/// The process ids and command lines of the session's processes that are in their terminal's
/// foreground group, the session's own shell left out.
///
/// WHY: `zmx list` names the session's own process as its `pid=`: the shell zmx started (`bash
/// -li`, `zsh -li`, `fish -l -i -C <init>`), which the agent runs under and which is in front
/// whenever the shell shows its prompt. It is left out by that id on every platform, on purpose:
/// an empty list is "only the session's shell is in front".
#[cfg(unix)]
fn probe_unix_session_root_pid(zmx_name: &str) -> Option<i64> {
    match super::unix_client::probe_session_info(zmx_name) {
        super::unix_client::SocketProbeOutcome::Alive(pid) => (pid > 0).then_some(pid),
        super::unix_client::SocketProbeOutcome::Missing
        | super::unix_client::SocketProbeOutcome::TimedOut
        | super::unix_client::SocketProbeOutcome::Unresponsive => None,
        super::unix_client::SocketProbeOutcome::ProtocolMismatch => {
            let zmx = require_zmx().ok()?;
            let result = run_zmx_probe_script(
                super::provider::build_zmx_process_snapshot_command(&zmx.executable_path),
                ZmxCommandOptions {
                    stdout_limit_bytes: Some(GXSERVER_ZMX_PROCESS_SNAPSHOT_STDOUT_LIMIT_BYTES),
                    ..ZmxCommandOptions::default()
                },
            )
            .ok()?;
            if result.exit_code != 0 {
                return None;
            }
            let names = [zmx_name.to_string()];
            super::provider::parse_zmx_root_pids(&result.stdout, &names)
                .get(zmx_name)
                .copied()
        }
    }
}

#[cfg(unix)]
fn foreground_commands(zmx_name: &str) -> Option<Vec<(i64, String)>> {
    let shell = probe_unix_session_root_pid(zmx_name)?;
    #[cfg(target_os = "macos")]
    {
        let rows = super::process_table_macos::process_tree_rows(&[shell]);
        Some(
            rows.iter()
                .filter(|row| row.pid() != shell)
                .filter(|row| {
                    super::process_table_macos::process_group_and_foreground(row.pid())
                        .is_some_and(|(group, foreground)| group == foreground)
                })
                .map(|row| (row.pid(), row.command().to_string()))
                .collect(),
        )
    }
    // Linux reads the session's tree from /proc (session_tree.rs); the script ran `zmx list` only.
    #[cfg(not(target_os = "macos"))]
    {
        let rows = super::session_tree::linux_process_tree_rows(&[shell]);
        Some(
            rows.iter()
                .filter(|row| row.pid() != shell)
                .filter(|row| {
                    linux_group_and_foreground(row.pid())
                        .is_some_and(|(group, foreground)| group == foreground)
                })
                .map(|row| (row.pid(), row.command().to_string()))
                .collect(),
        )
    }
}

/// `/proc/<pid>/stat`'s process group and terminal foreground group (fields 5 and 8).
#[cfg(all(unix, not(target_os = "macos")))]
fn linux_group_and_foreground(pid: i64) -> Option<(i64, i64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name in parentheses may hold spaces; the fields after it are plain.
    let rest = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After ")": state(3) ppid(4) pgrp(5) session(6) tty_nr(7) tpgid(8).
    let group = fields.get(2)?.parse::<i64>().ok()?;
    let foreground = fields.get(5)?.parse::<i64>().ok()?;
    (foreground > 0).then_some((group, foreground))
}
