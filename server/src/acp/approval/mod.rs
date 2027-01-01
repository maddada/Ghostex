//! Approval levels and client-side permission policy for ACP (Non-CLI) sessions.
//!
//! Four levels live on the model list's Mode row:
//! - `ask`: ask before edits and commands
//! - `auto-edits`: auto-approve edit/delete/move strictly inside the session folder and writable
//!   roots (symlink-resolved) using an explicit allowlist of understood tool shapes; ask for
//!   commands and anything else
//! - `auto`: use the agent's own advertised ACP automatic mode when available, else behave like `ask`
//! - `full-access`: auto-approve everything
//!
//! Read-only tools (`read`, `search`, `think`) are auto-approved when the agent offers a one-time
//! allow option and `rawInput` does not carry a shell/command field. Auto-approvals strictly choose
//! `allow_once` (never `allow_always`) so Ghostex never writes permanent rules into the agent's own
//! allowlist.

use std::collections::VecDeque;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::delete_check;
use crate::domain::DomainStateError;

mod agent_commands;
mod agent_modes;
mod evaluate;
mod level;
mod mutation_targets;
mod patch_paths;
mod path_resolving;
mod session_params;
mod starting_level;
mod target_keys;
mod tool_category;

pub use agent_commands::*;
pub use agent_modes::*;
pub use evaluate::*;
pub use level::*;
pub use mutation_targets::*;
use patch_paths::*;
pub use path_resolving::*;
pub use session_params::*;
pub use starting_level::*;
use target_keys::*;
pub use tool_category::*;
