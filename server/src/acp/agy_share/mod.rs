//! One `agy acp` for the Native Antigravity chats that can share one, once it is turned on
//! (`identity.rs`, `SHARE_SETTING`; off by default).
//!
//! - `identity.rs`: which chats may share, and what belongs to one chat alone.
//! - `link.rs`: what a chat's host starts in place of `agy`: it joins the shared one, or becomes the
//!   chat's own.
//! - `command.rs`: the two internal commands of `ghostex` all this runs as.
//! - `start.rs`: starts the shared `agy` inside the sharing program (acp/codex_share/serve.rs).
//! - `router.rs`: whose message is whose, and what a chat that is gone leaves behind.
//! - `shells.rs`: gives each chat's commands and hooks that chat's own variables.
//! - `guard.rs`: keeps one chat's agent from writing into another chat.
//! - `tool_servers.rs`: ends the tool servers `agy` keeps after a chat was closed.
//!
//! CDXC:AgentProviders 2027-01-01 DECISION:
//! User, on a page of memory savings, picked "One Antigravity for all chats", told that "If Antigravity crashes, every reply it is writing stops." Scope: Native chats at Full permissions, on Linux; every other chat keeps an `agy` of its own.
//! WHY only those: `agy` lets each conversation of a process message every other one (its built-in `send_message`), without asking anybody. Measured with agy 1.6.7: in a shared `agy`, a chat that had to ask before each command got one run through a chat with full permissions, and nobody was asked. Between two processes the same message never arrives. Chats at Full permissions can each do all of that alone, so there sharing opens nothing, and a chat whose permissions are lowered leaves for an `agy` of its own (`link.rs`).
//! WHY it pays: measured with agy 1.6.7 against a stand-in for Google, five chats after two turns each used 837 MB with an `agy` each and 318 MB with one, twelve used 1820 MB and 339 MB. agy's own `--process-per-session` keeps the chats apart and saves nothing.
//! SEE-ALSO: server/src/acp/host/run_generic.rs (starts it), agent_hooks/plugin_sources.rs and notify_runtime.rs (its hooks), memory_guard/usage.rs and resources/snapshot.rs (its memory), ghostex_tools/launch.rs (`note_for_this_chat`).

mod command;
mod guard;
#[cfg_attr(not(unix), allow(dead_code))]
mod identity;
#[cfg(unix)]
mod link;
#[cfg(unix)]
mod router;
#[cfg(all(test, unix))]
mod router_tests;
#[cfg(unix)]
mod shells;
#[cfg(unix)]
mod start;
#[cfg(unix)]
mod tool_servers;

pub(super) use command::link_command;
pub use command::run_command;
pub(crate) use guard::checked_root;
pub(super) use guard::ready;
pub(crate) use identity::note_sign_in;
pub(super) use identity::{may_share, HostFacts};

use super::codex_share::Program;

/// The internal subcommand of what a chat's host starts in place of `agy` ([`link`]).
pub const LINK_COMMAND: &str = "acp-agy-link";

pub(super) static ANTIGRAVITY: Program = Program {
    command: "acp-agy-share",
    folder: "agy-share",
    agent: "Antigravity",
    // Both together stay below the time the host gives `initialize` (host/transport.rs).
    start_limit: std::time::Duration::from_secs(12),
};

/// The link tells its host that the chat runs in a shared `agy`, and which process that is.
pub(super) const SHARED: &str = "ghostex/shared";
/// The host asks the link to move the chat to its own agent before changing permissions.
pub(super) const LEAVE: &str = "ghostex/leave";
/// Tells the host that the message with this request id reached `agy` (host/transport.rs, `start_prompt`).
pub(super) const TAKEN: &str = "ghostex/taken";
/// The link tells the sharing program the chat's own variables, before anything else.
#[cfg(unix)]
const CHAT: &str = "ghostex/chat";

/// The name Ghostex's own tool server has in this chat, set for its hooks in a shared `agy`.
pub(crate) const TOOLS_NAME_ENV: &str = "GHOSTEX_TOOLS_SERVER_NAME";
/// The folder with one file of variables per chat of a shared `agy`, named by conversation.
pub(crate) const CHATS_ENV: &str = "GHOSTEX_SHARED_AGENT_CHATS";

/// What [`TAKEN`] looks like for the message with this request id.
#[cfg(unix)]
fn taken(id: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "jsonrpc": "2.0", "method": TAKEN, "params": { "id": id } })
}
