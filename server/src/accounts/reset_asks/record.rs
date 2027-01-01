//! What was asked about which resets, and what the user answered: one row in the `metadata` table.

use std::sync::{Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::accounts::{
    model::{Provider, SavedAccount},
    store,
};
use crate::domain::DomainStateError;

const ASKS_KEY: &str = "agents.accounts.resetAsks.v1";

/// What the user made of a question.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Answer {
    /// Plan work with Ghostex AI, and use the resets.
    Plan,
    /// Use the resets.
    Use,
    /// Let them expire: nothing uses them by itself any more.
    Expire,
    /// Auto-redeem uses them, and no work is planned.
    NoWork,
    /// Put away with Not needed.
    Dismissed,
    /// Answered in the user's own words, which Ghostex AI reads: asked again as the reminder.
    Words,
}

impl Answer {
    /// The user said yes to using the resets.
    pub(super) fn uses(self) -> bool {
        matches!(self, Self::Plan | Self::Use)
    }
}

/// One reset a question is about.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AskedReset {
    /// `reset_key`: the same on every computer the account is saved on.
    pub key: String,
    pub account_id: String,
    /// The provider's own id for it, to use it while the account's resets can't be read.
    #[serde(default)]
    pub credit_id: String,
    pub expires_at: String,
    /// The model it is limited to ("Fable").
    #[serde(default)]
    pub scope: Option<String>,
    /// How many the user was asked about that are still there (a Claude grant can hold several).
    pub left: usize,
}

impl AskedReset {
    pub(super) fn expires(&self) -> Option<DateTime<Utc>> {
        parse_time(&self.expires_at)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Ask {
    pub provider: Provider,
    pub project_id: String,
    pub session_id: String,
    pub tag: String,
    /// Auto-redeem was on, so it asks about work only.
    pub auto_redeem: bool,
    pub resets: Vec<AskedReset>,
    pub asked_at: String,
    /// The reminder went out, or the question itself came in the last 24 hours.
    #[serde(default)]
    pub reminded: bool,
    /// The alert it is in. Questions that come together share one.
    #[serde(default)]
    pub notification_id: Option<String>,
    /// What its alert says, while this look still has to send it.
    #[serde(skip)]
    pub alert: Option<String>,
    #[serde(default)]
    pub answer: Option<Answer>,
    #[serde(default)]
    pub answered_at: Option<String>,
}

impl Ask {
    pub(super) fn has(&self, key: &str) -> bool {
        self.resets.iter().any(|reset| reset.key == key)
    }

    pub(super) fn is(&self, project_id: &str, session_id: &str, tag: &str) -> bool {
        self.project_id == project_id
            && self.session_id == session_id
            && self.tag.eq_ignore_ascii_case(tag)
    }

    pub(super) fn waits(&self) -> bool {
        matches!(self.answer, None | Some(Answer::Words))
    }

    /// When its first reset that is still there expires.
    pub(super) fn soonest(&self) -> Option<DateTime<Utc>> {
        self.resets
            .iter()
            .filter(|reset| reset.left > 0)
            .filter_map(AskedReset::expires)
            .min()
    }
}

/// An answer given on another of the user's computers about a reset an account here has too.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PeerAnswer {
    pub server_id: String,
    pub key: String,
    pub answer: Answer,
    pub answered_at: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Saved {
    pub asks: Vec<Ask>,
    pub peers: Vec<PeerAnswer>,
}

impl Saved {
    /// Whether a question that still waits is in this alert.
    pub(super) fn is_in_alert(&self, notification_id: &str) -> bool {
        self.asks
            .iter()
            .any(|ask| ask.waits() && ask.notification_id.as_deref() == Some(notification_id))
    }
}

/// One change at a time. Taken before the to-dos' own lock, never while holding it.
pub(super) fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn read(db: &Connection) -> Saved {
    db.query_row(
        "SELECT value FROM metadata WHERE key=?1",
        [ASKS_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str(&raw).ok())
    .unwrap_or_default()
}

pub(super) fn write(db: &Connection, saved: &Saved) -> Result<(), DomainStateError> {
    db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
        rusqlite::params![
            ASKS_KEY,
            serde_json::to_string(saved).map_err(store::error)?,
            Utc::now().to_rfc3339()
        ],
    )
    .map_err(store::error)?;
    Ok(())
}

pub(super) fn parse_time(at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// Names one reset the same way on every computer its account is saved on. Hashed, because the
/// other computers are told it (`/api/readResetAsks`) and an identity is an account's own.
pub(in crate::accounts) fn reset_key(
    account: &SavedAccount,
    credit_id: &str,
    expires_at: DateTime<Utc>,
) -> String {
    let named = format!(
        "{}|{}|{credit_id}|{}",
        account.provider.id(),
        account.identity,
        expires_at.timestamp()
    );
    hex::encode(Sha256::digest(named.as_bytes()))[..32].to_string()
}
