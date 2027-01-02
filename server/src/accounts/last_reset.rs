//! When an account's last limit reset was used here, and by whom: an account row's `lastReset`
//! (`{at, by, name?, chat?}`), read from the security log, where every use is recorded
//! (`accounts.redeemReset` in server/accounts_http.rs, `autopilot.useLimitReset` in
//! autopilot_reset.rs). A reset used outside Ghostex, or on another computer, isn't in this log.
//!
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/accounts/resets_row.rs (the line in
//! Settings, which takes the newest of the connected computers' answers), the phone's Usage › Limits.
use crate::audit::StoredEntry;
use rusqlite::{Connection, OptionalExtension as _};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// One used reset, as the log has it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Used {
    at_ms: i64,
    actor: String,
    actor_id: Option<String>,
}

/// The newest use of each account, and how far into the log it was read.
#[derive(Default)]
struct Seen {
    read_to: u64,
    used: HashMap<String, Used>,
}

impl Seen {
    /// Reads what was added to the log since the last time; all of it when the file got shorter.
    fn follow(&mut self, log: &Path) {
        let Ok(mut file) = std::fs::File::open(log) else {
            *self = Self::default();
            return;
        };
        let length = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        if length < self.read_to {
            *self = Self::default();
        }
        if length == self.read_to || file.seek(SeekFrom::Start(self.read_to)).is_err() {
            return;
        }
        let mut added = Vec::new();
        if file.read_to_end(&mut added).is_err() {
            return;
        }
        // A line still being written waits for the next read.
        let Some(end) = added.iter().rposition(|byte| *byte == b'\n') else {
            return;
        };
        self.read_to += end as u64 + 1;
        for line in String::from_utf8_lossy(&added[..end]).lines() {
            if !line.contains("redeemReset") && !line.contains("useLimitReset") {
                continue;
            }
            if let Ok(entry) = serde_json::from_str::<StoredEntry>(line) {
                self.note(entry);
            }
        }
    }

    fn note(&mut self, entry: StoredEntry) {
        let used = matches!(
            entry.action.as_str(),
            "accounts.redeemReset" | "autopilot.useLimitReset"
        ) && matches!(entry.outcome.as_str(), "done" | "approved");
        if let Some(account) = entry.target.filter(|_| used) {
            self.used.insert(
                account,
                Used {
                    at_ms: entry.at_ms,
                    actor: entry.actor.kind,
                    actor_id: entry.actor.id,
                },
            );
        }
    }
}

/// Puts `lastReset` on each row whose account used a reset here.
pub(super) fn describe(db: &Connection, rows: &mut [Value]) {
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let used = {
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = seen.get_or_insert_with(Seen::default);
        seen.follow(crate::audit::live_log().path());
        seen.used.clone()
    };
    for row in rows {
        if let Some(used) = row["id"].as_str().and_then(|id| used.get(id)) {
            row["lastReset"] = value(db, used);
        }
    }
}

fn value(db: &Connection, used: &Used) -> Value {
    let (by, name, chat) = match (used.actor.as_str(), used.actor_id.as_deref()) {
        ("autopilot", _) => ("autopilot", None, None),
        ("session", session) | ("sharedToken", session @ Some(_)) => {
            ("agent", None, session.and_then(|id| chat_title(db, id)))
        }
        ("pairedDevice", device) => ("phone", device.and_then(|id| phone_name(db, id)), None),
        // The app, or a terminal outside Ghostex: the log can't tell them apart.
        _ => ("app", None, None),
    };
    let mut value = json!({
        "at": chrono::DateTime::from_timestamp_millis(used.at_ms).map(|at| at.to_rfc3339()),
        "by": by,
    });
    if let Some(name) = name {
        value["name"] = json!(name);
    }
    if let Some(chat) = chat {
        value["chat"] = json!(chat);
    }
    value
}

/// The title of the chat `<project>:<session>`, while Ghostex still has it.
fn chat_title(db: &Connection, actor: &str) -> Option<String> {
    let (project, session) = actor.split_once(':')?;
    db.query_row(
        "SELECT title FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        [project, session],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()
    .ok()
    .flatten()
    .flatten()
    .map(|title| title.trim().to_string())
    .filter(|title| !title.is_empty())
}

fn phone_name(db: &Connection, id: &str) -> Option<String> {
    crate::remote_access::repository::RemotePairingRepository::new(db)
        .list_devices()
        .ok()?
        .into_iter()
        .find(|device| device.id == id)
        .map(|device| device.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{Action, Actor, AuditLog, Outcome};

    /// A wrong "last used" looks as right as a true one, so nobody would report it.
    #[test]
    fn only_a_reset_that_was_used_counts_and_the_newest_wins() {
        let dir = crate::test_home::path().join("last-reset");
        let _ = std::fs::remove_dir_all(&dir);
        let log = AuditLog::open(dir.join("audit-log.jsonl"));
        let add = |at, kind: &str, actor: Actor, outcome: Outcome| {
            log.append_at(
                at,
                &Action::new(kind, "Use a limit reset").target("claude-1"),
                &actor,
                &outcome,
                None,
            )
            .unwrap();
        };
        let chat = || Actor::Session {
            session_id: "p:s".into(),
        };
        let mut seen = Seen::default();
        add(1_000, "accounts.redeemReset", chat(), Outcome::Done);
        add(
            2_000,
            "accounts.redeemReset",
            chat(),
            Outcome::Failed("It may not have gone through.".into()),
        );
        add(3_000, "accounts.signIn", chat(), Outcome::Done);
        seen.follow(log.path());
        assert_eq!(seen.used["claude-1"].at_ms, 1_000);
        assert_eq!(seen.used["claude-1"].actor_id.as_deref(), Some("p:s"));

        add(
            4_000,
            "autopilot.useLimitReset",
            Actor::Autopilot,
            Outcome::Done,
        );
        seen.follow(log.path());
        assert_eq!(seen.used["claude-1"].at_ms, 4_000);
        assert_eq!(seen.used["claude-1"].actor, "autopilot");

        // A log that starts over is read from its beginning.
        std::fs::remove_file(log.path()).unwrap();
        seen.follow(log.path());
        assert!(seen.used.is_empty());
    }
}
