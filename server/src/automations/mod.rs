//! Automations, split by concern: runtime and scheduler, the HTTP endpoint, run launch,
//! run results, definition normalization, SQLite records, launch targets and the
//! schedule math (whose file also holds the module's unit tests).
mod cron;
mod definitions;
mod endpoint;
mod events;
mod launch;
mod precheck;
mod records;
mod reminders;
mod report_to;
mod routine_tick;
mod routines_api;
mod run_results;
mod runtime;
mod schedule;
mod schedule_label;
mod schedule_zone;
mod targets;
mod values;

use definitions::*;
pub use endpoint::*;
use events::*;
pub(crate) use events::{
    listens_for_pull_requests, observe_pull_request_change, observe_session_activity,
};
use launch::*;
use precheck::run_precheck;
pub(crate) use precheck::{normalize_precheck, precheck_sentence, CALENDAR_TOOL, MAIL_TOOL};
pub(crate) use records::automations_in;
use records::*;
use reminders::*;
pub(crate) use reminders::{add_moved_reminder, let_go_of_reminders, pending_reminders};
use report_to::*;
pub(crate) use report_to::{
    automation_reports_to_of, list_automations_reporting_to_session, live_session_title,
    repoint_automations_reporting_to_session, AutomationReportTarget, AUTOMATION_REPORTS_TO_KEY,
};
use routine_tick::*;
pub(crate) use routine_tick::{routine_check_state, ROUTINE_MIN_GAP_MS};
pub(crate) use routines_api::*;
use run_results::*;
pub use runtime::*;
use schedule::*;
pub(crate) use schedule_label::{next_run_label, schedule_sentence};
use targets::*;
use values::*;
