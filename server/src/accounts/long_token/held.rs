//! The tokens this computer got from the user's other computers: whose they are, who sent them and
//! the day they end. Never a token: only its SHA-256, so that dropping one removes an account only
//! while it still holds exactly the login that was sent.

use std::sync::RwLock;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::super::store;
use crate::domain::DomainStateError;

/// CDXC:AgentProviders 2026-12-27 WHY:
/// Kept apart from the saved accounts (`agents.accounts.v1`): an older Ghostex rewrites that list
/// without the fields it doesn't know, and this computer would then no longer know which account
/// holds a sent token, so it could never drop it.
const KEY: &str = "accounts.longTokensHeld.v1";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Held {
    pub(crate) account_id: String,
    /// The saved account's identity (`email:organization`), so the token is found and dropped also
    /// after the account was removed from Ghostex here.
    pub(super) identity: String,
    /// The server id of the computer that sent it.
    pub(crate) from: String,
    pub(crate) from_name: String,
    pub(super) token_sha256: String,
    #[serde(default)]
    pub(crate) ends_at: Option<String>,
    /// The account has another login here since, and the token is still somewhere on this computer:
    /// only dropping it looks at it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) left: bool,
}

/// As of the last read or write, for the accounts reading, which has no database.
static HELD: RwLock<Vec<Held>> = RwLock::new(Vec::new());

pub(super) fn fingerprint(token: &str) -> String {
    hex::encode(Sha256::digest(token.trim().as_bytes()))
}

fn remember(held: Vec<Held>) {
    *HELD.write().unwrap_or_else(|e| e.into_inner()) = held;
}

pub(super) fn load(db: &Connection) {
    if let Ok(held) = read(db) {
        remember(held);
    }
}

/// The token the account runs on here.
pub(crate) fn find(account_id: &str) -> Option<Held> {
    find_any(account_id).filter(|held| !held.left)
}

/// Also one the account no longer runs on.
pub(super) fn find_any(account_id: &str) -> Option<Held> {
    HELD.read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|held| held.account_id == account_id)
        .cloned()
}

pub(super) fn all() -> Vec<Held> {
    HELD.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn read(db: &Connection) -> Result<Vec<Held>, DomainStateError> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [KEY], |row| {
            row.get(0)
        })
        .optional()
        .map_err(store::error)?;
    raw.map(|raw| serde_json::from_str(&raw).map_err(store::error))
        .unwrap_or_else(|| Ok(Vec::new()))
}

/// Keeps `held` for its account, or with `None` forgets the account's.
pub(super) fn keep(
    db: &Connection,
    account_id: &str,
    held: Option<Held>,
) -> Result<(), DomainStateError> {
    let mut all = read(db)?;
    all.retain(|other| other.account_id != account_id);
    all.extend(held);
    let raw = serde_json::to_string(&all).map_err(store::error)?;
    db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
        rusqlite::params![KEY, raw, chrono::Utc::now().to_rfc3339()],
    )
    .map_err(store::error)?;
    remember(all);
    Ok(())
}
