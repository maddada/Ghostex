//! The downgrade window: the bug report first, then which version, then its progress.
//!
//! It only draws and asks. app/downgrade_lifecycle.rs sends the report and runs the downgrade, and
//! tells the window what came of it, so nothing but a click on Downgrade in here starts one.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User, of the way out of a bad update: they must describe the issue first, then pick one of the five versions before it, with the one they had preselected; "First the report, then the version". When the report can't be sent, and only then, they can go on without it. Under the versions stands one sentence that is the same for every version: older ones don't have the fixes that came later.
//! SEE-ALSO: src/bin/native_modal_demo/downgrade.rs (preview of every step).

mod render;
mod state;

pub(crate) use state::*;
