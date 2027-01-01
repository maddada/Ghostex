//! The questions a session's agent asked that are still waiting on the user: every ```questions
//! form and question page (`ghostex show` with questions) in the whole conversation that nothing
//! has answered, withdrawn or asked again since. They are read by gx-chat-core's own parser (the
//! one behind the chat's Previous question pill), so the sidebar and the chat never disagree.
//!
//! Each session keeps a small ledger in memory, fed only the bytes its transcript grew by: the
//! replies that can ask or withdraw questions, the answers that came back, and how many messages
//! the user sent. A sweep every few seconds and every turn start and end bring it up to date, so
//! the count costs a file `stat` while nothing changes.
//!
//! CDXC:SessionStatus 2026-10-20 DECISION:
//! User: "when a session has open questions we must show an indicator in the sidebar and as notification ... i didn't know this session needed answers from me which is bad", then: "the pink dot ... should also appear when a session has open questions listed in its status text ... Please fix that so the pink dot shows whenever there are any open questions on a session, including inline HTML ones." gxserver records the session's open questions (`sessionChatOpenQuestions`) and the presentation adds them to `pendingQuestionCount`, so every client draws the pink question dot ("Answer requested") that Codex's own questions already use, also while the agent works. It never clears by looking at the session or by sending something else: only an answer (from the form, the page, or answers waiting in the session's queue), a withdrawal, or the same tags asked again clear a question. Supersedes the same day's rule that counted only the last turn and cleared on any message. Orchestrator threads are left out: their questions go to their orchestrator in its thread report.
//! CDXC:SessionStatus 2026-11-05 DECISION:
//! User (Q1285, "Yes, typed answers count"): a question the user answers in plain words in the chat ("Q12: yes", "Q13 = B", "Q14 skip"), after it was asked, on a line that is not a quote, in a message that is not a thread's report, is answered: it leaves the count, the pink dot and `answer requested (n)`, the chat's ? pill and the coordinator board's Needs you. Supersedes, in part, the 2026-10-20 rule above that only a form's, a page's or queued answers, a withdrawal or the same tags asked again clear a question; a message that only names a tag ("Q12 what does it mean?") still clears nothing. The reading is gx-chat-core's (`transcript/open_questions.rs` `said_in`, `Found::Said`), so every client agrees.
//! CDXC:Notifications 2026-10-20 DECISION:
//! Same request: one notification per turn that asked. When a turn ends with new open questions from that turn, its Finished feed row turns into Needs input, saying how many it asked; a turn that ended without attention (agents whose finished turn is idle) is raised to attention once, which sounds, shows the system notification and writes the feed row like any other wait for input. Questions from earlier turns never notify again.
//! SEE-ALSO: packages/gx-chat-core/src/transcript/open_questions.rs (what counts as asked, answered and withdrawn), server/src/presentation/session_projection.rs (`pendingQuestionCount`), server/src/voice_agent/question_forms.rs (the voice agent lists and answers these), server/src/visual_pages/questions.rs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ghostex_gx_chat_core::protocol::ChatMessage;
use ghostex_gx_chat_core::questions::resource_index::{self, ResourceEntry};
use ghostex_gx_chat_core::transcript::open_questions::{
    asker_entries, linkable_tags, settle_askers, share_answers, tags_answered_in_words, AskerKind,
    Found, TagState,
};
use ghostex_gx_chat_core::transcript::page_answers::answers_page_ids;
use ghostex_gx_chat_core::transcript::question_forms::{question_forms, QuestionForm};
use ghostex_gx_protocol::snooze;
use rusqlite::OptionalExtension;
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::{read_runtime_text, AppState};
use crate::session_chat::{
    boundary_fingerprint, read_incremental_transcript_messages, read_transcript_file_version,
    resolve_session_chat_transcript_agent, resolve_session_chat_transcript_path,
    session_chat_line_decoder, SessionChatBlock, SessionChatIncrementalState, SessionChatMessage,
    SessionChatRole, SessionChatTranscriptAgent, TranscriptFileVersion,
};
use crate::session_chat_follower::session_chat_agent_for_session;
use crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE;
use crate::storage::open_gxserver_database;
pub(crate) use answers_sent::{
    mark as mark_answers_sent, refresh_soon, sent_ids as read_answers_sent_ids,
    take_back as take_back_answers_sent, SENT_KEY as ANSWERS_SENT_KEY,
};
use stored::read_setting;
pub(crate) use tag_question::chat_question;

/// What a chat's row keeps about its questions and pages, by ids and tags that are the same
/// wherever the chat is: a coordinator that moves to another computer keeps what the user put off,
/// took off the list, opened, starred and answered. Its published pages are written anew there
/// ([`note_moved_in_page`]).
pub(crate) const KEPT_WITH_THE_CHAT: [&str; 11] = [
    answers_sent::SENT_KEY,
    withdrawn_tags::WITHDRAWN_TAGS_KEY,
    starred_pages::STARRED_KEY,
    taken_off::REMOVED_KEY,
    taken_off::REMOVED_AT_KEY,
    for_later::LATER_KEY,
    for_later::LATER_UNTIL_KEY,
    for_later::REMINDED_KEY,
    opened_pages::OPENED_KEY,
    opened_pages::OPENED_AT_KEY,
    opened_pages::READ_PINGS_KEY,
];

mod answers_sent;

mod stored;

mod tag_question;

mod asked_tags;
mod chat_ledger;
mod for_later;
mod id_lists;
mod open_count;
mod opened_pages;
mod published_pages;
mod read_transcript;
mod refresh_session;
mod saved_ledger;
mod settle_elsewhere;
mod starred_pages;
mod sweep;
mod taken_off;
mod tell_user;
mod unpasted_pages;
mod withdrawn_tags;

pub(crate) use asked_tags::*;
pub(crate) use chat_ledger::*;
pub(crate) use for_later::*;
pub(crate) use id_lists::*;
pub(crate) use open_count::*;
pub(crate) use opened_pages::*;
pub(crate) use published_pages::*;
use read_transcript::*;
pub(crate) use refresh_session::*;
use saved_ledger::*;
use settle_elsewhere::*;
pub(crate) use starred_pages::*;
pub(crate) use sweep::*;
pub(crate) use taken_off::*;
pub(crate) use tell_user::*;
pub(crate) use unpasted_pages::*;
pub(crate) use withdrawn_tags::*;
