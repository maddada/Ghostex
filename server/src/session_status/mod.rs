//! Agent activity status (working, attention, idle), split by concern. Every submodule is
//! glob re-exported here, so `crate::session_status::*` paths are unchanged.

use chrono::{SecondsFormat, TimeZone, Utc};
use serde_json::{Map, Value};

mod background_only_log;
mod model;
mod program_transition;
#[cfg(test)]
mod tests;
mod title_classify;
mod title_transition;
mod transition;
mod user_wait;

pub use model::*;
pub(crate) use model::{resolve_session_activity, ResolvedSessionActivity};
use program_transition::*;
use title_classify::*;
use title_transition::*;
pub use transition::*;
pub use user_wait::*;
