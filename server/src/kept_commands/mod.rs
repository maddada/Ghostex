//! Commands an agent left running with `ghostex wait --wake-me`: it ends its turn and may be
//! stopped, and its chat gets one message with the result when the command ends.
//!
//! CDXC:SessionSleep 2027-01-01 DECISION:
//! The user picked, of the ways to free the memory of chats that only wait for a command: "Ghostex does the waiting. The agent hands its command to Ghostex and stops. When the command ends, Ghostex wakes the chat with the result." So a chat with a kept command sleeps like any idle one, and every ending (also a stop, the deadline, a crash or a reboot) reaches its chat as exactly one message.
//! A coordinator's worker can use this too, but stays loaded: it owes the command's result, and the
//! CDXC:Coordinators 2026-11-06 DECISION in zmx/endpoint.rs keeps such a thread awake
//! (coordinators/live.rs `thread_owes_work`).
//!
//! CDXC:SessionSleep 2027-01-01 WHY: gxserver never runs the command and never receives it. The
//! agent's own `ghostex wait` starts a small runner (`runner.rs`) that leaves the agent's process
//! tree, and the runner starts the command: both keep the sandbox, the environment and the folder
//! of the agent's own tool call, so the command can do what the agent could and no more, and no
//! variable of it is written anywhere. gxserver gets the reason, the time and the runner's pid, and
//! reads the result from the folder it made for the two of them.
//!
//! What ends it (`watch.rs`): the command itself, its time, the agent (`ghostex wait cancel`, no
//! message), the user's stop in the chat, closing or moving the chat, quitting Ghostex with its
//! background service, and a reboot. Sleeping the chat, a message of the user's and a restart of
//! gxserver don't.

#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

mod display;
mod endpoint;
mod message;
mod runner;
mod store;
#[cfg(all(test, unix))]
mod tests;
mod watch;

use std::path::PathBuf;

pub(crate) use display::{add_to_details, identity, insert_into_frame, tasks_of};
pub(crate) use endpoint::handle;
pub(crate) use runner::is_runner_arguments;
#[cfg(unix)]
pub use runner::start as start_runner;
pub use runner::{deletes, run as run_runner};
pub(crate) use store::{
    bots, detail, follow_restored, has_any, is_kept_id, stop, stop_all, stop_everything, StopBy,
};
pub(crate) use watch::{start, stop_for_move};

/// The hidden `ghostex` command the runner is started as.
pub const RUNNER_COMMAND: &str = "wait-runner";
/// What the runner and the `ghostex wait` that started it say to each other, one line each.
pub const GO: &str = "go";
pub const STARTED: &str = "started";
pub const NOT_STARTED: &str = "not started: ";
pub const HEARD: &str = "heard";

const OUTPUT_FILE: &str = "output.log";
const RESULT_FILE: &str = "result.json";

/// The folder one command's output and result are in, readable by this user alone.
fn folder(paths: &crate::paths::GxserverPaths, id: &str) -> PathBuf {
    all_folders(paths).join(id)
}

fn all_folders(paths: &crate::paths::GxserverPaths) -> PathBuf {
    paths.root_dir.join("kept-commands")
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
