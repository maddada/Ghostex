//! How agents write times of day for the user, as Settings > General > Time format says: one line
//! a chat is told once, and again only when the setting changed or the chat lost it.
//!
//! CDXC:TimeFormat 2026-12-31 WHY:
//! The user wants `1:30 PM` everywhere (the DECISION is in packages/i18n/src/clock.rs), and what
//! agents write is a large part of what they read: replies, cards, Live pages, briefs. Told nothing,
//! an agent writes `13:30` as often as not. The line travels like the one about pictures
//! (picture_rule.rs, which says why the next message carries it and not the launch note).

use rusqlite::Connection;
use serde_json::Value;

use super::picture_rule::{read_told, record_told, told_after};
use crate::coordinators::SessionKey;

const METADATA_PREFIX: &str = "sessionTimeRule:";

const TWELVE: &str = "Write times of day the user reads (replies, cards, pages, titles, briefs) like 1:30 PM, never 13:30. What a command, a file or a log needs keeps its own form.";
const TWENTY_FOUR: &str = "Write times of day the user reads (replies, cards, pages, titles, briefs) like 13:30, never 1:30 PM. What a command, a file or a log needs keeps its own form.";

/// The line a chat is due, and what to record once it went.
#[derive(Clone, Debug)]
pub(crate) struct TimeNote {
    pub(crate) line: &'static str,
    told: String,
}

fn now() -> (&'static str, &'static str) {
    if crate::clock_text::hour24() {
        (ghostex_i18n::clock::TWENTY_FOUR_HOUR, TWENTY_FOUR)
    } else {
        (ghostex_i18n::clock::TWELVE_HOUR, TWELVE)
    }
}

/// The line that goes with this chat's next message; `None` when it already knows.
pub(crate) fn time_note_due(
    db: &Connection,
    key: &SessionKey,
    session: &Value,
) -> Option<TimeNote> {
    // Unit tests assert exact messages, which must not depend on this note.
    if cfg!(test) {
        return None;
    }
    let (id, line) = now();
    let told = told_after(id, session);
    (read_told(db, METADATA_PREFIX, key).as_deref() != Some(told.as_str()))
        .then_some(TimeNote { line, told })
}

/// The line for a conversation that starts, or starts over after `/clear` or compaction, recorded
/// as told: the hook prints it into the agent's context at once.
pub(crate) fn time_line_at_start(db: &Connection, key: &SessionKey) -> Option<&'static str> {
    if cfg!(test) {
        return None;
    }
    let (id, line) = now();
    record_told(db, METADATA_PREFIX, key, id);
    Some(line)
}

/// Records that `note` reached the chat.
pub(crate) fn record_time_note(db: &Connection, key: &SessionKey, note: &TimeNote) {
    record_told(db, METADATA_PREFIX, key, &note.told);
}
