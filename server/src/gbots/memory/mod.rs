//! A GBot's memory: `MEMORY.md` (dated notes that load into every chat within 200 lines / 24 KB,
//! older ones moved to `memory/archive.md`), topic notes it reads when the work touches them
//! (`memory/<topic>.md`), a daily log gxserver writes of what it did (`memory/log/`), a journal of
//! every change with undo (outside the folder), and the shared preferences every GBot reads.
//!
//! - [`entries`]: the dated note format; [`budget`]: what loads and making room.
//! - [`topics`], [`log`], [`prefs`]: the topic notes, the daily log, the shared preferences.
//! - [`journal`], [`store`]: every write, locked per bot, journaled, then the instruction files
//!   rewritten; [`redact`]: secrets kept out of the files.
//! - [`ops`]: the `/api/gbots` memory ops; [`notify`]: open chats told to read their brief again.
//!
//! - [`reflect`]: after work, a background pass on the Quick tasks model saves what was learned;
//!   [`recall`]: the notes that may matter, named when a task arrives.
//!
//! CDXC:GBots 2026-12-11 DECISION:
//! User (Q1254 "Build it: background pass"): GBots save what they learned on their own (reflect.rs, one short background model call after a finished piece of work, nothing in the chat, every note journaled with Undo and marked auto) and are told which topic and archived notes may matter when a task reaches them (recall.rs, word matching, no model call); the bot's `memoryEnabled` switch turns both off. Supersedes the 2026-11-09 Q-C A rule "no automatic recall before each turn and no background pass that notices facts". Memory still loads through the generated CLAUDE.md / AGENTS.md and `ghostex gbots brief`, never a per-turn hook, and every write still goes through gxserver so the budget, the journal and secret redaction always apply.

mod budget;
mod entries;
mod journal;
mod log;
mod notify;
mod ops;
mod prefs;
mod recall;
mod redact;
mod reflect;
mod store;
mod topics;

pub(crate) use budget::{within_budget, MEMORY_MAX_BYTES, MEMORY_MAX_LINES};
pub(crate) use log::append_line as append_log_line;
pub(crate) use log::observe_activity;
// A GBot's desk peeks at its notes and its daily log (gbots/desk.rs).
pub(crate) use entries::{expired as memory_entry_expired, parse as parse_memory_entries};
pub(crate) use log::recent as recent_log;
pub(crate) use notify::{tell_every_bot, tell_open_chats};
pub(crate) use ops::{coordinator_remember, handles, run, MemoryCaller};
pub(crate) use prefs::PREFERENCES_MAX_LINES;
pub(crate) use recall::with_recall;
pub(crate) use reflect::observe_activity as observe_reflection;
pub(crate) use topics::index_lines as topic_index_lines;
// Team files (gbots/team_file/) read and write starter notes the way memory does.
pub(crate) use journal::{journal_path, FileChange};
pub(crate) use redact::redact;
pub(crate) use store::{
    bot_lock as bot_memory_lock, commit as commit_memory, read_file as read_memory_file,
    read_to_change as read_memory_to_change,
};
pub(crate) use topics::{list as topic_list, relative_path as topic_path, stem_of as topic_stem};
