//! Which processes below the shared Codex are whose, for everything that counts, lists or stops a
//! chat's processes.
//!
//! CDXC:AgentProviders 2026-12-28 WHY:
//! A chat's own process tree (its `zmx`, its host) no longer holds its Codex, nor the commands Codex runs for it. Its commands still carry the chat's `ZMX_SESSION` (`identity.rs` gives it to the conversation), the mark that already finds a dev server that left its session's tree, so they are counted with the chat and can be stopped for it. The Codex itself is no single chat's: its host reports `childPid` 0 and names it only as `sharedAgent`, so nothing that stops or measures a chat by its process ever reaches the program the other chats run in.

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::Value;

/// A process as the readers of the process table have it: pid, parent, command line.
pub(crate) type Row<'a> = (u32, u32, &'a str);

/// The chat of each command below a shared Codex: the topmost process that carries a session, with
/// that session. What it started is below it and needs no mark.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn shared_codex_commands(
    rows: &[Row],
    session_of: impl FnMut(u32) -> Option<String>,
) -> HashMap<u32, String> {
    walk(rows, sharing_programs(rows), session_of).0
}

/// The sharing programs, their agent and what serves all chats, each with the agent's name.
pub(crate) fn shared_programs(rows: &[Row], commands: &HashSet<u32>) -> HashMap<u32, &'static str> {
    let mut found = HashMap::new();
    for (pid, _, command) in rows {
        let Some(agent) = super::shared_agent(command) else {
            continue;
        };
        let its = walk(rows, VecDeque::from([*pid]), |pid| {
            commands.contains(&pid).then(String::new)
        });
        found.extend(its.1.into_iter().map(|pid| (pid, agent)));
    }
    found
}

/// `codex` (a shared Codex, or the account's wrapper around it) and what is below it, without the
/// commands of the chats: one of those can be a `codex` too, on another login.
pub(crate) fn without_commands(
    rows: &[Row],
    codex: u32,
    session_of: impl FnMut(u32) -> Option<String>,
) -> HashSet<u32> {
    walk(rows, VecDeque::from([codex]), session_of).1
}

pub(crate) fn sharing_programs(rows: &[Row]) -> VecDeque<u32> {
    rows.iter()
        .filter(|(_, _, command)| super::is_share_command_line(command))
        .map(|(pid, ..)| *pid)
        .collect()
}

fn walk(
    rows: &[Row],
    mut open: VecDeque<u32>,
    mut session_of: impl FnMut(u32) -> Option<String>,
) -> (HashMap<u32, String>, HashSet<u32>) {
    let mut commands = HashMap::new();
    let mut programs = HashSet::new();
    if open.is_empty() {
        return (commands, programs);
    }
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, parent, _) in rows {
        children.entry(*parent).or_default().push(*pid);
    }
    while let Some(program) = open.pop_front() {
        if !programs.insert(program) {
            continue;
        }
        for child in children.get(&program).into_iter().flatten() {
            match session_of(*child) {
                Some(session) => {
                    commands.insert(*child, session);
                }
                None => open.push_back(*child),
            }
        }
    }
    (commands, programs)
}

/// The process this chat's Codex runs as, its own or the shared one: to look at, never to stop.
pub(crate) fn agent_process(host_state: &Value) -> Option<i64> {
    [
        host_state.get("childPid"),
        host_state.pointer("/sharedAgent/codexPid"),
    ]
    .into_iter()
    .flatten()
    .find_map(|pid| pid.as_i64().filter(|pid| *pid > 0))
}

/// Tells one start of a chat's agent from the next: its own process, or in a shared Codex the host
/// that brought the chat there.
pub(crate) fn agent_run(host_state: &Value) -> Option<i64> {
    [
        host_state.get("childPid"),
        host_state.pointer("/sharedAgent/hostPid"),
    ]
    .into_iter()
    .flatten()
    .find_map(|pid| pid.as_i64().filter(|pid| *pid > 0))
}
