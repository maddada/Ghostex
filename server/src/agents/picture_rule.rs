//! Whether agents hide private things in the pictures they show the user: the one line that tells a
//! chat which of the two holds, said once and again only when it changed or the chat lost it.
//!
//! CDXC:ScreenshotMode 2026-12-27 DECISION:
//! User: "let's add setting to disable that and make it disabled by default to save tokens and effort please (in settings next to broadcast mode should be disableable fully pls (at least we dont tel agents to blur images after that is disabled from then on". So Agents hide private things in pictures (`agentsHideInPictures`) is off by default, and no text of Ghostex asks an agent to blur, cover or check a picture while it is off.
//!
//! CDXC:ScreenshotMode 2026-12-27 WHY:
//! No text of Ghostex ever asked for it: agents blurred on their own whenever a brief called a screenshot private, so staying silent would change nothing and the off side has to say that pictures go in as they are. It rides the next message (session_chat_queue_runtime/send.rs `CoordinatorNotes`), which also reaches chats that already run and a new thread's brief, and Claude Code's and Codex's SessionStart hook (agents/activity.rs), which hands it back after `/clear` and compaction. The launch note is not used: a running agent keeps the one it started with.
//! Broadcast mode wins: a chat told that pictures go in as they are hears that this no longer holds while it is on.
//! SEE-ALSO: agents/broadcast_note.rs, packages/settings-catalog/src/pages/broadcast_mode.rs, apps/desktop/src/app/window/settings_modal/tabs/broadcast_mode.rs.

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::coordinators::SessionKey;
use crate::paths::GxserverPaths;

/// The settings key.
pub(crate) const PICTURES_SETTING: &str = "agentsHideInPictures";

const METADATA_PREFIX: &str = "sessionPictureRule:";

const AS_THEY_ARE: &str = "Pictures you show the user go in as they are, even if a brief says otherwise: never blur, cover, crop or check them for private things, or ask another agent to, unless the user asks for it themselves or Broadcast mode is on.";
const HIDE: &str =
    "In pictures you show the user, blur or cover private things such as names, emails and keys.";
const BROADCASTING: &str = "Broadcast mode is on: until it is off, the rule that pictures go in as they are does not hold.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PictureRule {
    AsTheyAre,
    Hide,
    /// The setting is off, but Broadcast mode is on: nothing is said, except to a chat that was
    /// told pictures go in as they are.
    Broadcasting,
}

impl PictureRule {
    fn now(paths: &GxserverPaths) -> Self {
        let hide = crate::held_settings::read_with_held(paths)
            .unwrap_or_else(|_| crate::shared_settings_file::read_shared_settings(paths))
            .and_then(|settings| settings.get(PICTURES_SETTING).and_then(Value::as_bool))
            .unwrap_or(false);
        if hide {
            Self::Hide
        } else if crate::session_chat_notice::screenshot_mode_on_at(paths) {
            Self::Broadcasting
        } else {
            Self::AsTheyAre
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::AsTheyAre => "asTheyAre",
            Self::Hide => "hide",
            Self::Broadcasting => "broadcasting",
        }
    }

    fn line(self) -> &'static str {
        match self {
            Self::AsTheyAre => AS_THEY_ARE,
            Self::Hide => HIDE,
            Self::Broadcasting => BROADCASTING,
        }
    }
}

/// The line a chat is due, and what to record once it went.
#[derive(Clone, Debug)]
pub(crate) struct PictureNote {
    pub(crate) line: &'static str,
    told: String,
}

fn metadata_key(prefix: &str, key: &SessionKey) -> String {
    format!("{prefix}{}:{}", key.0, key.1)
}

/// What the chat was last told: the rule's id, and the compaction it was told after (agents whose
/// hook can't hand it back only). `prefix` names the rule, as time_rule.rs is told the same way.
pub(super) fn read_told(db: &Connection, prefix: &str, key: &SessionKey) -> Option<String> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [metadata_key(prefix, key)],
        |row| row.get(0),
    )
    .ok()
}

/// What a chat told `rule` now is recorded as: the rule's id, with the newest compaction for agents
/// whose hook can't hand the line back after one.
pub(super) fn told_after(rule: &str, session: &Value) -> String {
    let compaction = if super::standing_role::hook_hands_role_back(session) {
        None
    } else {
        crate::coordinators::newest_compaction_for_session(session)
    };
    match compaction {
        Some(compaction) => format!("{rule}|{compaction}"),
        None => rule.to_string(),
    }
}

/// The line that goes with this chat's next message; `None` when it already knows.
pub(crate) fn picture_note_due(
    db: &Connection,
    paths: &GxserverPaths,
    key: &SessionKey,
    session: &Value,
) -> Option<PictureNote> {
    // Unit tests assert exact messages, which must not depend on this note.
    if cfg!(test) {
        return None;
    }
    let rule = PictureRule::now(paths);
    let told = read_told(db, METADATA_PREFIX, key);
    let told_rule = told
        .as_deref()
        .map(|told| told.split_once('|').map_or(told, |(rule, _)| rule));
    if rule == PictureRule::Broadcasting && told_rule != Some(PictureRule::AsTheyAre.id()) {
        return None;
    }
    let now = told_after(rule.id(), session);
    (told.as_deref() != Some(now.as_str())).then(|| PictureNote {
        line: rule.line(),
        told: now,
    })
}

/// The line for a conversation that starts, or starts over after `/clear` or compaction, recorded
/// as told: the hook prints it into the agent's context at once.
pub(crate) fn picture_line_at_start(
    db: &Connection,
    paths: &GxserverPaths,
    key: &SessionKey,
) -> Option<&'static str> {
    if cfg!(test) {
        return None;
    }
    let rule = PictureRule::now(paths);
    if rule == PictureRule::Broadcasting {
        // Its new context holds no earlier line to take back.
        let _ = db.execute(
            "DELETE FROM metadata WHERE key = ?1",
            [metadata_key(METADATA_PREFIX, key)],
        );
        return None;
    }
    record_told(db, METADATA_PREFIX, key, rule.id());
    Some(rule.line())
}

/// Records that `note` reached the chat.
pub(crate) fn record_picture_note(db: &Connection, key: &SessionKey, note: &PictureNote) {
    record_told(db, METADATA_PREFIX, key, &note.told);
}

pub(super) fn record_told(db: &Connection, prefix: &str, key: &SessionKey, told: &str) {
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![
            metadata_key(prefix, key),
            told,
            chrono::Utc::now().to_rfc3339()
        ],
    );
}
