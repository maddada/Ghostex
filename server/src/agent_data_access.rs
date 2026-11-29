//! What Ghostex reads from the agents on this computer: the sign-ins explanation's OK and the Read
//! chats from outside Ghostex switch, both shown in the What Ghostex reads section of Settings ›
//! Accounts (desktop and phone).
//!
//! CDXC:AgentDataAccess 2026-11-29 DECISION:
//! User (Q5481 "explain only", keep as is, then Q191-Q192 on the mockup page): Settings › Accounts
//! explains in plain words which Claude and Codex sign-ins Ghostex reads, where from and why, with
//! one OK. "make that accept work accross all my machines not just 1 machine pls": the OK is one
//! synced setting (`agentSignInsOk`), so an OK on any computer or the phone counts on all of them.
//! Before the OK nothing changes: Ghostex keeps reading the sign-ins as before and the explanation
//! just waits at the top of the page.
//!
//! CDXC:AgentDataAccess 2026-11-29 DECISION:
//! User (Q5482 "one global switch", then Q193-Q194): one switch, Read chats from outside Ghostex
//! (`readChatsOutsideGhostex`), on by default, never asked about, synced to every computer, on
//! Settings › Accounts. Off means "only chats Ghostex started": Search by Prompt, Import Sessions
//! (Quick Access › Sessions › External), session search and the Last 30 days chart read only the
//! conversations of sessions Ghostex started, and conversations imported earlier are hidden while
//! it is off. Ghostex still reads the history of the chats it starts, since that is how it shows
//! them.
//!
//! SEE-ALSO: packages/find/src/scan/scope.rs (`SessionScope`), server/src/agent_prompt_search.rs,
//! server/src/external_sessions.rs, server/src/chat_search/, server/src/accounts/history.rs,
//! apps/desktop/src/app/window/settings_modal/tabs/accounts/agent_reads.rs,
//! apps/mobile/app/src/accounts/AgentReadsSection.tsx, packages/gx-core/src/settings_sync/settings_keys.rs.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use ghostex_find::scan::SessionScope;
use serde_json::{json, Value};

use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;

/// The sign-ins explanation's OK: `{}` until someone says OK, then `{ "computer", "at" }`.
pub(crate) const SIGN_INS_OK_SETTING: &str = "agentSignInsOk";
/// Read chats from outside Ghostex (on by default).
pub(crate) const OUTSIDE_CHATS_SETTING: &str = "readChatsOutsideGhostex";

/// Whether a settings object lets Ghostex read chats from outside Ghostex (absent: yes).
pub(crate) fn outside_chats_allowed_in(settings: Option<&Value>) -> bool {
    settings
        .and_then(|settings| settings.get(OUTSIDE_CHATS_SETTING))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Whether this computer's settings let Ghostex read chats from outside Ghostex. Find asks on every
/// keystroke, so the answer is kept until the settings file changes.
pub(crate) fn outside_chats_allowed(paths: &GxserverPaths) -> bool {
    static CACHE: OnceLock<Mutex<Option<(PathBuf, Option<SystemTime>, bool)>>> = OnceLock::new();
    let file = paths
        .app_config_dir
        .join(crate::shared_settings_file::SETTINGS_FILE_NAME);
    let modified = std::fs::metadata(&file)
        .and_then(|meta| meta.modified())
        .ok();
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(guard) = cache.lock() {
        if let Some((cached_file, cached_modified, allowed)) = guard.as_ref() {
            if *cached_file == file && *cached_modified == modified && modified.is_some() {
                return *allowed;
            }
        }
    }
    let settings = crate::shared_settings_file::read_shared_settings(paths);
    let allowed = outside_chats_allowed_in(settings.as_ref());
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((file, modified, allowed));
    }
    allowed
}

/// The agent conversation ids of the sessions Ghostex started (current and earlier ones),
/// lowercase. Conversations imported from outside Ghostex are not among them.
pub(crate) fn ghostex_started_session_ids(paths: &GxserverPaths) -> HashSet<String> {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return HashSet::new();
    };
    // The query reads every row whatever server recorded it, so no server id is needed.
    DomainRepository::new(&db, "")
        .list_ghostex_started_agent_session_ids()
        .map(|ids| ids.into_iter().map(|id| id.to_lowercase()).collect())
        .unwrap_or_default()
}

/// The chats a history reader may read on this computer: all of them, or only Ghostex's own while
/// Read chats from outside Ghostex is off.
pub(crate) fn session_scope(paths: &GxserverPaths) -> SessionScope {
    if outside_chats_allowed(paths) {
        SessionScope::all()
    } else {
        SessionScope::only(ghostex_started_session_ids(paths))
    }
}

/// Whether a session row is a conversation imported from outside Ghostex.
pub(crate) fn is_imported_session(row: &Value) -> bool {
    row.pointer("/runtimeSettings/externalSession")
        .and_then(Value::as_bool)
        == Some(true)
}

/// `/api/readAgentDataAccess`: the OK and the switch as this computer has them, for the phone's
/// Accounts screen, which changes them with `updateSettingsPatch` like any settings write
/// (apps/mobile/app/src/accounts/AgentReadsSection.tsx). An older computer answers `notFound`, and
/// the phone then leaves the section out.
pub(crate) fn read_endpoint_value(paths: &GxserverPaths) -> Value {
    let settings = crate::shared_settings_file::read_shared_settings(paths);
    let ok = settings
        .as_ref()
        .and_then(|settings| settings.get(SIGN_INS_OK_SETTING))
        .filter(|ok| ok.get("at").and_then(Value::as_str).is_some())
        .cloned()
        .unwrap_or(Value::Null);
    json!({
        "signInsOk": ok,
        "readChatsOutsideGhostex": outside_chats_allowed_in(settings.as_ref()),
    })
}
