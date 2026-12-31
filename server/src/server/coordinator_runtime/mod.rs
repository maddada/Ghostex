//! The coordinator supervisor: every two seconds it looks at every open thread and tells its
//! coordinator when the thread finished a turn, started waiting on an answer, or was closed.
//! Also the HTTP glue for the coordinator endpoints and coordinator creation.
//!
//! CDXC:Coordinators 2026-09-30 WHY:
//! firstmate's lesson: supervision must cost the coordinator nothing until something needs it. gxserver already knows every thread's state from agent hooks, so it watches and the coordinator only wakes for a report; the coordinator never polls, sleeps or runs `wait-for-text`. A report is marked delivered only after the send succeeded, so a restart or a coordinator busy with a question card delays a report but never loses or repeats it.
//! SEE-ALSO: server/src/coordinators/ (records, states, report text), server/src/delayed_sends.rs (the same stability-window idea for one watched agent).

use super::*;

use crate::coordinators::{
    self, agent_message, classify_thread_session, clear_thread_pending_message,
    record_thread_report_at, report_body, set_thread_observed_working, set_thread_resolved,
    MessageSender, SessionKey, ThreadProgress, ThreadRecord, ThreadReport, ThreadState,
};
use crate::presentation::effective_lifecycle_state;
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;

use super::coordinator_active_sends::{
    deliver_active_send, enqueue_active_send, take_due_active_sends, PendingActiveSend,
};
use super::coordinator_compaction::{
    enqueue_note_if_holding, run_coordinator_compaction, CompactionStart,
    CoordinatorCompactionTracker, NoteHold, QueuedCoordinatorNote, QueuedNoteThread,
};
use super::coordinator_report_retry::{
    announce_round, clear_retry, init_report_retry, pause_for_outage, pause_for_usage_limit,
    record_failed_round, waits_for_retry, FailureStreak,
};
use super::{
    after_approval, coordinator_compaction, coordinator_held_cards, coordinator_remote_note,
    coordinator_remote_runtime, coordinator_upkeep, session_stall_runtime, side_chat_http,
};

mod autopilot_question;
mod board_http;
mod convert_http;
mod deliver;
mod done_pages;
mod empryo;
mod hygiene;
mod limit_resume;
mod memory;
mod nudge;
mod opencode_delivery;
mod opencode_mirrors;
mod pending_message;
mod pipeline_wakes;
mod post_compaction;
mod scout;
mod senders;
mod sending;
mod start_role;
mod supervise;
mod thread_note_http;
mod tick;
mod turn_reading;

pub(in crate::server) use autopilot_question::ask_coordinator_about_thread;
pub(crate) use board_http::*;
pub(crate) use convert_http::*;
use deliver::*;
pub(super) use done_pages::*;
use empryo::*;
use hygiene::*;
pub(crate) use limit_resume::*;
pub(super) use memory::now_ms;
pub(super) use memory::*;
use nudge::*;
use opencode_delivery::*;
pub(super) use opencode_delivery::{forget_opencode_wait, opencode_file, OpenCodeFile};
use opencode_mirrors::*;
use pending_message::*;
pub(super) use pipeline_wakes::*;
use post_compaction::*;
pub(super) use senders::*;
pub(crate) use sending::*;
pub(crate) use start_role::*;
use supervise::*;
pub(crate) use thread_note_http::*;
pub(crate) use tick::*;
use turn_reading::*;

#[cfg(test)]
pub(in crate::server) use deliver::delivery_reply_status_for_test;
#[cfg(test)]
pub(in crate::server) use memory::{DeliveryItem, ReportKind, SupervisorMemory};
#[cfg(test)]
pub(in crate::server) use opencode_delivery::{
    age_opencode_wait_for_test, take_opencode_settlement, OpenCodeSettlement,
};
#[cfg(test)]
pub(in crate::server) use opencode_mirrors::{
    collect_followed_opencode_targets, refresh_followed_opencode_mirrors,
};
#[cfg(test)]
pub(in crate::server) use tick::tick;
