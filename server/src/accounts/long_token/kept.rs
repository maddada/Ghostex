//! The normal sign-ins that one-year ones took the place of on this computer: locked away, sealed
//! like every secret Ghostex keeps, until the user goes back to them or they end by themselves.
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User approved this on the page "Claude accounts: sign in once a year, on every computer": "The
//! old one is locked away on that same computer … The way back is one click, for one account or
//! all. A normal sign-in only lives about 30 days, so after that going back means signing in once
//! more."
//!
//! SEE-ALSO: night_cover/change_over.rs (locks one away and puts it back).

use std::sync::RwLock;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::super::store;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

/// In the database and not beside the tokens, whose file an older Ghostex rewrites without what it
/// doesn't know.
const KEY: &str = "accounts.keptSignIns.v1";
/// How long Claude's normal sign-in lives when it doesn't say it.
const SIGN_IN_DAYS: i64 = 30;
/// An ended one is thrown away only then, in case the clock was wrong.
const FORGET_AFTER_DAYS: i64 = 7;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Kept {
    account_id: String,
    sealed: String,
    ends_at: DateTime<Utc>,
}

/// As of the last read or write. Only accounts and days leave this file, except through [`open`].
static KEPT: RwLock<Vec<Kept>> = RwLock::new(Vec::new());

fn remembered() -> Vec<Kept> {
    KEPT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The day the account's locked away sign-in ends, while there is one that still works.
pub(super) fn until(account_id: &str) -> Option<DateTime<Utc>> {
    remembered()
        .into_iter()
        .find(|kept| kept.account_id == account_id && kept.ends_at > Utc::now())
        .map(|kept| kept.ends_at)
}

/// The accounts with a locked away sign-in that still works.
pub(super) fn accounts() -> Vec<String> {
    let now = Utc::now();
    remembered()
        .into_iter()
        .filter(|kept| kept.ends_at > now)
        .map(|kept| kept.account_id)
        .collect()
}

pub(super) fn load(db: &Connection) {
    if let Ok(kept) = read(db) {
        *KEPT.write().unwrap_or_else(|e| e.into_inner()) = kept;
    }
}

fn read(db: &Connection) -> Result<Vec<Kept>, DomainStateError> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [KEY], |row| {
            row.get(0)
        })
        .optional()
        .map_err(store::error)?;
    raw.map(|raw| serde_json::from_str(&raw).map_err(store::error))
        .unwrap_or_else(|| Ok(Vec::new()))
}

fn write(db: &Connection, all: Vec<Kept>) -> Result<(), DomainStateError> {
    let raw = serde_json::to_string(&all).map_err(store::error)?;
    db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
        rusqlite::params![KEY, raw, Utc::now().to_rfc3339()],
    )
    .map_err(store::error)?;
    *KEPT.write().unwrap_or_else(|e| e.into_inner()) = all;
    Ok(())
}

/// Locks away `login`, the credentials Claude Swap holds for the account.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// The slot gets the one-year sign-in right after this, so this one commit goes to the disk at
/// once: with the database's usual `synchronous=NORMAL` a power cut could lose it (storage/setup.rs).
pub(super) fn put(
    paths: &GxserverPaths,
    db: &Connection,
    account_id: &str,
    login: &str,
) -> Result<(), DomainStateError> {
    let ends_at = serde_json::from_str::<Value>(login)
        .ok()
        .and_then(|login| login["claudeAiOauth"]["refreshTokenExpiresAt"].as_i64())
        .and_then(DateTime::from_timestamp_millis)
        .unwrap_or_else(|| Utc::now() + chrono::Duration::days(SIGN_IN_DAYS));
    let sealed = crate::vault::seal(paths, login).map_err(DomainStateError::bad_request)?;
    let mut all = read(db)?;
    all.retain(|other| other.account_id != account_id);
    all.push(Kept {
        account_id: account_id.to_string(),
        sealed,
        ends_at,
    });
    db.pragma_update(None, "synchronous", "FULL")
        .map_err(store::error)?;
    let written = write(db, all);
    let _ = db.pragma_update(None, "synchronous", "NORMAL");
    written
}

/// The login itself, to put it back: Claude's part and what belongs to it. `None` when there is
/// none that still works; an error when it can't be opened now.
pub(super) fn open(
    paths: &GxserverPaths,
    account_id: &str,
) -> Result<Option<Map<String, Value>>, DomainStateError> {
    let Some(kept) = remembered()
        .into_iter()
        .find(|kept| kept.account_id == account_id && kept.ends_at > Utc::now())
    else {
        return Ok(None);
    };
    let closed = || {
        DomainStateError::bad_request(
            "The account's locked away sign-in can't be opened now. Unlock the computer, then try again.",
        )
    };
    let login = crate::vault::unseal(paths, &kept.sealed).map_err(|_| closed())?;
    let mut login: Map<String, Value> = serde_json::from_str(&login).map_err(|_| closed())?;
    // The rest is not the login's, and by now older than what the account's slot has.
    login.retain(|key, _| matches!(key.as_str(), "claudeAiOauth" | "trustedDeviceToken"));
    Ok(Some(login))
}

pub(super) fn forget(db: &Connection, account_id: &str) {
    keep_only(db, |kept| kept.account_id != account_id);
}

/// Forgets the ones that ended.
pub(super) fn tidy(db: &Connection) {
    let oldest = Utc::now() - chrono::Duration::days(FORGET_AFTER_DAYS);
    keep_only(db, |kept| kept.ends_at > oldest);
}

fn keep_only(db: &Connection, wanted: impl Fn(&Kept) -> bool) {
    if remembered().iter().all(&wanted) {
        return;
    }
    if let Ok(mut all) = read(db) {
        all.retain(&wanted);
        let _ = write(db, all);
    }
}
