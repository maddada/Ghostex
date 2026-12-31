use super::model::{Provider, Registry};
use crate::domain::DomainStateError;
use rusqlite::{Connection, OptionalExtension};
use std::sync::RwLock;
const KEY: &str = "agents.accounts.v1";
/// Grok's part of the registry, in a record of its own: a Ghostex from before Grok accounts can't
/// read a provider it doesn't know, and one such account in `KEY` would hide Claude's and Codex's.
const GROK_KEY: &str = "agents.accounts.grok.v1";
/// The logins the user turned off, as of the last registry read or write, so usage discovery
/// (which has no database) can skip them.
static USER_DISABLED: RwLock<Vec<(Provider, String)>> = RwLock::new(Vec::new());
/// The logins a session reported expired (login_expired.rs), kept the same way for usage discovery.
static LOGIN_EXPIRED: RwLock<Vec<(Provider, String, String)>> = RwLock::new(Vec::new());
/// Every saved login's name (the nickname the user gave it in Settings > Accounts, or its email),
/// kept the same way for cards built without a database (`saved_name`).
static SAVED_NAMES: RwLock<Vec<(Provider, String, String)>> = RwLock::new(Vec::new());
/// Every saved login a session could be switched to by hand (turned on, signed in here, with a
/// slot): provider, id and the name cards show, kept the same way for the coordinator's relayed
/// account cards (coordinators/relay.rs `relay_card`, built without a database).
static SWITCHABLE: RwLock<Vec<(Provider, String, String)>> = RwLock::new(Vec::new());
/// The accounts that keep their chats apart (apart.rs), kept the same way for that card.
static KEPT_APART: RwLock<Vec<String>> = RwLock::new(Vec::new());
static LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether the registry was read since gxserver started (so `user_disabled` is known).
pub(crate) fn loaded() -> bool {
    LOADED.load(std::sync::atomic::Ordering::Relaxed)
}
fn remember_user_disabled(registry: &Registry) {
    let next = registry
        .accounts
        .iter()
        .filter(|account| account.user_disabled)
        .map(|account| (account.provider, account.selector.clone()))
        .collect();
    *USER_DISABLED.write().unwrap_or_else(|e| e.into_inner()) = next;
    *LOGIN_EXPIRED.write().unwrap_or_else(|e| e.into_inner()) = registry
        .accounts
        .iter()
        .filter_map(|account| {
            let at = account.login_expired_at.clone()?;
            Some((account.provider, account.selector.clone(), at))
        })
        .collect();
    *SAVED_NAMES.write().unwrap_or_else(|e| e.into_inner()) = registry
        .accounts
        .iter()
        .map(|account| {
            (
                account.provider,
                account.selector.clone(),
                account.name.clone(),
            )
        })
        .collect();
    *SWITCHABLE.write().unwrap_or_else(|e| e.into_inner()) = registry
        .accounts
        .iter()
        .filter(|account| {
            !account.user_disabled
                && account.login_expired_at.is_none()
                && !account.selector.is_empty()
        })
        .map(|account| (account.provider, account.id.clone(), account.display_name()))
        .collect();
    *KEPT_APART.write().unwrap_or_else(|e| e.into_inner()) = registry
        .accounts
        .iter()
        .filter(|account| account.keep_apart)
        .map(|account| account.id.clone())
        .collect();
    LOADED.store(true, std::sync::atomic::Ordering::Relaxed);
}
/// Whether the account `id` keeps its chats apart.
pub(crate) fn keeps_apart(id: &str) -> bool {
    let kept = KEPT_APART.read().unwrap_or_else(|e| e.into_inner());
    kept.iter().any(|kept| kept == id)
}
/// The saved logins of `provider` a session could be switched to by hand: `(id, name)`.
pub(crate) fn switchable(provider: Provider) -> Vec<(String, String)> {
    SWITCHABLE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(p, _, _)| *p == provider)
        .map(|(_, id, name)| (id.clone(), name.clone()))
        .collect()
}
/// Whether the user turned off the saved login in `provider`'s slot `selector`.
pub(crate) fn user_disabled(provider: Provider, selector: &str) -> bool {
    USER_DISABLED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(p, s)| *p == provider && s == selector)
}
/// When a session reported that the saved login in `provider`'s slot `selector` expired.
pub(crate) fn login_expired(provider: Provider, selector: &str) -> Option<String> {
    LOGIN_EXPIRED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(p, s, _)| *p == provider && s == selector)
        .map(|(_, _, at)| at.clone())
}
/// The name Settings > Accounts shows for the saved login in `provider`'s slot `selector`.
pub(crate) fn saved_name(provider: Provider, selector: &str) -> Option<String> {
    SAVED_NAMES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(p, s, _)| *p == provider && s == selector)
        .map(|(_, _, name)| name.clone())
}
/// Whether Grok's part has anything to keep, so a computer without Grok accounts gets no record.
fn holds_anything(grok: &Registry) -> bool {
    !(grok.accounts.is_empty()
        && grok.removed_accounts.is_empty()
        && grok.defaults.is_empty()
        && grok.new_session_accounts.is_empty()
        && grok.last_used_accounts.is_empty()
        && grok.grok_at_limit == Default::default())
}
fn stored(db: &Connection, key: &str) -> Result<Option<Registry>, DomainStateError> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key=?1", [key], |r| {
            r.get(0)
        })
        .optional()
        .map_err(error)?;
    raw.map(|s| serde_json::from_str(&s).map_err(error))
        .transpose()
}
/// Whether Grok's accounts can be saved: not while their record can't be read ([`write`]).
pub(super) fn keeps_grok(db: &Connection) -> bool {
    stored(db, GROK_KEY).is_ok()
}
/// Splits Grok's part off `registry`, which keeps the rest.
fn take_grok(registry: &mut Registry) -> Registry {
    let (grok, others) = std::mem::take(&mut registry.accounts)
        .into_iter()
        .partition(|account| account.provider == Provider::Grok);
    registry.accounts = others;
    let grok_id = |id: &String| id.starts_with(super::endpoint::GROK_ID_PREFIX);
    let (removed, kept) = std::mem::take(&mut registry.removed_accounts)
        .into_iter()
        .partition(grok_id);
    registry.removed_accounts = kept;
    Registry {
        accounts: grok,
        removed_accounts: removed,
        defaults: registry
            .defaults
            .remove_entry(&Provider::Grok)
            .into_iter()
            .collect(),
        new_session_accounts: registry
            .new_session_accounts
            .remove_entry(&Provider::Grok)
            .into_iter()
            .collect(),
        last_used_accounts: registry
            .last_used_accounts
            .remove_entry(&Provider::Grok)
            .into_iter()
            .collect(),
        grok_at_limit: std::mem::take(&mut registry.grok_at_limit),
        limits_order: Vec::new(),
        kept_apart: Default::default(),
    }
}
pub(crate) fn read(db: &Connection) -> Result<Registry, DomainStateError> {
    let mut registry = stored(db, KEY)?.unwrap_or_default();
    // Grok's record alone being unreadable must not hide the other accounts.
    if let Some(grok) = stored(db, GROK_KEY).ok().flatten() {
        registry.accounts.extend(grok.accounts);
        registry.removed_accounts.extend(grok.removed_accounts);
        registry.defaults.extend(grok.defaults);
        registry
            .new_session_accounts
            .extend(grok.new_session_accounts);
        registry.last_used_accounts.extend(grok.last_used_accounts);
        registry.grok_at_limit = grok.grok_at_limit;
    }
    super::codex_identity_migration::apply(db, &mut registry);
    super::moved_slots::apply(db, &mut registry);
    super::apart::fill(db, &mut registry)?;
    remember_user_disabled(&registry);
    Ok(registry)
}
pub(crate) fn write(db: &Connection, value: &Registry) -> Result<(), DomainStateError> {
    let mut others = value.clone();
    let grok = take_grok(&mut others);
    let save = |key: &str, part: &Registry| -> Result<(), DomainStateError> {
        db.execute("INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",rusqlite::params![key,serde_json::to_string(part).map_err(error)?,chrono::Utc::now().to_rfc3339()]).map_err(error)?;
        Ok(())
    };
    // A record that can't be read (a newer Ghostex's) is left alone, never emptied.
    let kept = match stored(db, GROK_KEY) {
        Ok(kept) => kept.is_some(),
        Err(_) if holds_anything(&grok) => {
            return Err(DomainStateError::bad_request(
                "Ghostex can't read the Grok accounts saved on this computer. Update Ghostex, then try again.",
            ));
        }
        Err(_) => false,
    };
    // Both or neither.
    db.execute_batch("SAVEPOINT agent_accounts")
        .map_err(error)?;
    let saved = save(KEY, &others).and_then(|()| {
        if kept || holds_anything(&grok) {
            save(GROK_KEY, &grok)?;
        }
        db.execute_batch("RELEASE agent_accounts").map_err(error)
    });
    if saved.is_err() {
        let _ = db.execute_batch("ROLLBACK TO agent_accounts; RELEASE agent_accounts");
    }
    saved?;
    // A failed save must leave discovery and switching on the last committed preference.
    remember_user_disabled(value);
    Ok(())
}
pub(crate) fn error(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("Account operation failed: {error}"),
    }
}

/// The agents (`claude`, `codex`) whose every saved account is signed out on this computer. One
/// with no saved account may still have its own login, so it is not listed.
pub(crate) fn signed_out_providers(db: &Connection) -> Vec<&'static str> {
    let Ok(registry) = read(db) else {
        return Vec::new();
    };
    [(Provider::Claude, "claude"), (Provider::Codex, "codex")]
        .into_iter()
        .filter(|(provider, _)| {
            let mut saved = registry
                .accounts
                .iter()
                .filter(|account| account.provider == *provider && !account.user_disabled)
                .peekable();
            saved.peek().is_some()
                && saved.all(|account| {
                    account.synced.is_some()
                        || account.disabled.is_some()
                        || account.login_expired_at.is_some()
                })
        })
        .map(|(_, name)| name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::model::SavedAccount;

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL, updatedAt TEXT NOT NULL)",
        )
        .unwrap();
        db
    }

    fn account(provider: Provider, id: &str) -> SavedAccount {
        serde_json::from_value(serde_json::json!({
            "id": id, "provider": provider, "selector": "2", "identity": id, "name": id,
            "color": "#000000", "eligible": true, "sharedHistory": true,
        }))
        .unwrap()
    }

    #[test]
    fn grok_accounts_are_kept_where_an_older_ghostex_never_reads_them() {
        let db = db();
        let mut registry = Registry::default();
        registry
            .accounts
            .push(account(Provider::Claude, "claude-a"));
        write(&db, &registry).unwrap();
        assert!(stored(&db, GROK_KEY).unwrap().is_none());

        registry.accounts.push(account(Provider::Grok, "grok_b"));
        registry.removed_accounts = vec!["codex-x".into(), "grok_y".into()];
        registry
            .last_used_accounts
            .insert(Provider::Grok, "grok_b".into());
        write(&db, &registry).unwrap();
        let raw: String = db
            .query_row("SELECT value FROM metadata WHERE key=?1", [KEY], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(!raw.contains("grok"), "{raw}");
        let read_back = read(&db).unwrap();
        assert_eq!(read_back.accounts.len(), 2);
        assert_eq!(read_back.removed_accounts, ["codex-x", "grok_y"]);
        assert_eq!(read_back.last_used_accounts[&Provider::Grok], "grok_b");

        // Removing the last one empties its record too.
        registry.accounts.pop();
        registry.last_used_accounts.clear();
        registry.removed_accounts.clear();
        write(&db, &registry).unwrap();
        assert_eq!(read(&db).unwrap().accounts.len(), 1);
    }

    #[test]
    fn a_grok_record_that_cannot_be_read_is_left_alone() {
        let db = db();
        db.execute(
            "INSERT INTO metadata VALUES (?1, 'from a newer Ghostex', '')",
            [GROK_KEY],
        )
        .unwrap();
        let mut registry = Registry::default();
        registry
            .accounts
            .push(account(Provider::Claude, "claude-a"));
        write(&db, &registry).unwrap();
        assert_eq!(read(&db).unwrap().accounts.len(), 1);
        assert!(!keeps_grok(&db));
        registry.accounts.push(account(Provider::Grok, "grok_b"));
        assert!(write(&db, &registry).is_err());
        let raw: String = db
            .query_row(
                "SELECT value FROM metadata WHERE key=?1",
                [GROK_KEY],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(raw, "from a newer Ghostex");
    }
}
