//! One `codex app-server` for all Native Codex chats that can share one, once the user turned that
//! on (`identity.rs`, `SHARE_SETTING`; off by default).
//!
//! - `identity.rs`: which chats may share a program, and what belongs to one chat alone.
//! - `connect.rs`: the chat host's side: reach the sharing program, starting it when none runs.
//! - `serve.rs`: the sharing program (`ghostex acp-codex-share`), which owns Codex.
//! - `processes.rs`: which processes below the shared Codex belong to which chat.
//! - `alive.rs`: whether Codex still answers.
//! - `router.rs`: whose message is whose, and what happens to a chat whose host is gone.
//! - `outbox.rs`: what waits for one chat host to read it.
//!
//! `connect.rs`, `serve.rs`, `alive.rs` and `outbox.rs` know nothing of Codex's messages: Native
//! Antigravity chats share their `agy` through them too ([`Program`], acp/agy_share/).
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User, asked whether all Native Codex chats should run in one Codex program although a crash then stops them all at once: "let's please do this too for native chat". Scope: Native chats only. Terminal Codex sessions keep a Codex of their own (`--no-daemon`, the 2026-09-28 DECISION in agents/codex_daemon.rs, which stands), because Codex's own shared server hands every session the environment of the one that started it. Here nothing of one chat reaches another: the program runs with no chat's variables, and each chat's own ones go with its conversation (`identity.rs`).
//! WHY our own program between the chats and Codex, and not Codex's own socket (`--listen unix://`): that socket has no key, so anything that can open it could start a conversation without a sandbox. Codex stays on its stdin and stdout, and our socket asks for the key first.
//! WHY it pays: measured with codex-cli 0.180.0, ten chats used 414 MB with a Codex each and 132 MB with one, this program included.
//! SEE-ALSO: server/src/acp/driver_codex/start.rs (starts or joins it), agent_hooks/ancestor_session.rs (a command below it runs in a session although no `zmx` is above it), memory_guard/processes_linux.rs and resources/ (which chat its commands belong to, through `processes.rs`).

#[cfg(unix)]
pub(in crate::acp) mod alive;
#[cfg(unix)]
pub(in crate::acp) mod connect;
pub(in crate::acp) mod identity;
#[cfg(unix)]
pub(in crate::acp) mod outbox;
pub(crate) mod processes;
#[cfg(unix)]
pub(in crate::acp) mod router;
#[cfg(all(test, unix))]
mod router_tests;
#[cfg(unix)]
pub(in crate::acp) mod serve;

#[cfg(unix)]
pub(super) use connect::{connect, ShareLink};
pub(super) use identity::{
    per_chat_config, share_or_own, turned_on, ChatFacts, ShareSpec, Sharing,
};

/// What the sharing program says before the connections end with a Codex that did not crash, with
/// an [`EndReason`].
pub(super) const GOODBYE: &str = "ghostex/codexEnds";

/// Why a conversation can't be opened again: its last turn still runs, and Codex works for others
/// ([`router::Router::leave`]). Shown in the chat as it is.
pub(super) const NOT_STOPPED: &str = "Codex didn't stop the last reply of this chat, and other chats are working in the same Codex. Ghostex starts Codex again as soon as they are done. Send your message again then.";

/// Why Codex ends although chats are open.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum EndReason {
    /// It does not stop the turn of a chat that is gone.
    NotStopped,
    /// The memory guard asked for it: it used too much.
    Memory,
    /// Linux ended it because memory ran out (acp/out_of_memory.rs). A Codex of its own for each
    /// chat would need more, so this is no crash that makes them stop sharing.
    Kernel,
    /// It answers no request any more (`alive.rs`). The chats are told nothing, so they take it for
    /// the crash it is as good as, and stop sharing after a second one.
    Frozen,
}

/// [`EndReason::Kernel`] as a chat reads it.
pub(super) const ENDED_BY_KERNEL: &str = "kernel";

/// The internal subcommand the sharing program runs as.
pub const SHARE_COMMAND: &str = "acp-codex-share";

/// A kind of sharing program: one per agent whose chats can share it.
#[cfg_attr(not(unix), allow(dead_code))]
pub(in crate::acp) struct Program {
    /// The internal subcommand it runs as.
    pub(in crate::acp) command: &'static str,
    /// Its folder in the runtime folder, and how its key and its log are named.
    pub(in crate::acp) folder: &'static str,
    /// The agent's name, for a reason or a log line.
    pub(in crate::acp) agent: &'static str,
    /// How long a chat waits for another one that starts it, and then for its own start.
    pub(in crate::acp) start_limit: std::time::Duration,
}

/// Codex answers `initialize` in well under a second; a cold disk takes longer.
pub(in crate::acp) static CODEX: Program = Program {
    command: SHARE_COMMAND,
    folder: "codex-share",
    agent: "Codex",
    start_limit: std::time::Duration::from_secs(45),
};

/// Entry point of `ghostex acp-codex-share`.
pub fn run_share_command(args: &[String]) -> i32 {
    #[cfg(unix)]
    {
        serve::run(&CODEX, args, |order, files| {
            serve::start_codex(order, files, identity::login_of_this_program)
        })
    }
    #[cfg(not(unix))]
    {
        let _ = args;
        1
    }
}

/// Whether these arguments of a `ghostex` process make it a sharing program, whichever agent's.
pub(crate) fn is_share_arguments(arguments: &[String]) -> bool {
    arguments
        .get(1)
        .is_some_and(|word| shared_agent_of_command(word).is_some())
}

/// Whether `command` (a process's whole command line) is a sharing program, whichever agent's.
pub(crate) fn is_share_command_line(command: &str) -> bool {
    shared_agent(command).is_some()
}

/// The name of the agent that the sharing program with this command line owns.
pub(crate) fn shared_agent(command: &str) -> Option<&'static str> {
    shared_agent_of_command(command.split_whitespace().nth(1)?)
}

fn shared_agent_of_command(word: &str) -> Option<&'static str> {
    [&CODEX, &super::agy_share::ANTIGRAVITY]
        .into_iter()
        .find(|program| program.command == word)
        .map(|program| program.agent)
}
