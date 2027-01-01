//! A Codex history of their own for the Codex chats a coordinator's workers start.
//!
//! CDXC:Coordinators 2026-12-18 DECISION:
//! GitHub #1795, user: "i want to show regular threads/coordinators in the codex but for worker threads i want to put them in a different profile always so they dont fill their sidebar with useless sesssions they dont care about. also keep in mind we need to mirror the MCPs and connectors as much as possible so those sessions can access those mcps and connectors when possible". Always, so there is no setting for workers; the user's own chats have one, `codexShowGhostexChats` (launch.rs).
//!
//! CDXC:Coordinators 2026-12-18 WHY:
//! Measured on codex-cli 0.178.0: the Codex app and `codex resume` list every chat in a Codex folder's `sessions/` and in its SQLite database, whatever program started it, and the local server refuses to filter by program. So only another folder AND another database hide a chat. A chat can be resumed or forked only from the folder that holds it (naming its file's path does not help), so a chat stays where it was first saved: a worker from before this, or a chat opened from the user's own history, stays in the normal one, and a worker that was promoted or unlinked, or a fork of one, stays here.
//! The workers' folder is a view of the folder they would have used (`home.rs`), never a copy: a copied login or MCP sign-in is signed out by the first refresh on either side.
//! It is in Ghostex's data folder rather than `~/.codex-profiles`, whose folders Ghostex shows and edits as profiles of the user's own (Agents Hub, agent sync, hooks, folder trust, Import Chats).
//! SEE-ALSO: packages/paths/src/codex_workers.rs (the folders and variables), server/src/zmx/codex_wrapper.rs (Terminal-based Codex), server/src/acp/driver_codex/ (Native), packages/find/src/scan/codex.rs (Search by Prompt).

mod exec;
mod home;
mod launch;
mod sandbox;

pub use exec::run_if_requested;
pub(crate) use exec::{apply, through_account};
pub(crate) use launch::launch_environment;

/// The chat id a word of a command is, quotes around it aside.
fn chat_id(word: &str) -> Option<String> {
    let id = word.trim_matches(|c: char| !c.is_ascii_hexdigit());
    let is_id = id.len() == 36
        && id.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    is_id.then(|| id.to_ascii_lowercase())
}
