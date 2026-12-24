//! Whether Flow works by itself on this computer.

use crate::flow_lanes::flow_on_in;
use crate::server::title_generation::{
    background_job_enabled, quick_tasks_off, BACKGROUND_MODEL_FLOW_LANES_KEY,
};
use crate::server::AppState;
use crate::session_chat_catch_up::read_settings_arc;

/// Flow is on here, and so are "Let Flow keep lanes organized" and the Background model that does
/// the work. The New lane box and Flow's chat are asked for, so they only need Flow itself.
///
/// Asked on every change of a chat, with Flow off too, so it reads the kept settings once.
pub(super) fn organizes(state: &AppState) -> bool {
    let settings = read_settings_arc(&state.paths);
    flow_on_in(Some(&settings))
        && background_job_enabled(&settings, BACKGROUND_MODEL_FLOW_LANES_KEY)
        && !quick_tasks_off(&settings)
}
