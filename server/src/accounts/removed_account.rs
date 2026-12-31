//! Chats whose saved Claude or Codex account was removed from Ghostex.
//!
//! CDXC:AgentProviders 2026-12-30 DECISION:
//! User (Q3646, GitHub #3251 part 4): in a chat whose Claude or Codex account was removed from
//! Ghostex, show a button "Use this computer's login". Nothing changes without a click; after it
//! the chat runs on the computer's own login (`~/.claude` / `~/.codex`) and sends what was waiting.
//! Existing 2026-10-24 wake behavior (wake_account.rs: moving a sleeping chat on wake to another
//! usable saved account when one exists) stays intact, and a chat never moves to the computer's
//! own login without an explicit user action.
//! SEE-ALSO: server/src/accounts/endpoint.rs (`select` with `useOwnLogin`),
//! server/src/accounts/cli.rs (`switchSession` with `useOwnLogin`),
//! server/src/accounts/restart.rs, server/src/session_chat_agent_restart.rs,
//! packages/gx-chat-core/src/menus/native_accounts.rs,
//! packages/gx-core/src/sidebar_accounts/items.rs.

use std::collections::{BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::{apart::Stays, endpoint, launch, model::*, store, wake_account};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
};
use crate::storage::open_gxserver_database;

/// Card action id for switching a removed-account chat onto the computer's own login.
/// Rides the `restartAgent` lane so desktop, web and installed phones (11.2.1+) all send it.
pub(crate) const ACTION_USE_OWN_LOGIN: &str = "useOwnLogin";
/// Names the card of a chat whose removed account kept its chats apart (no own-login button).
pub(crate) const ACTION_KEPT_APART: &str = "removedKeptApart";
/// Button label required by Q3646.
pub(crate) const USE_OWN_LOGIN_LABEL: &str = "Use this computer's login";

/// A chat's removed-account binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemovedAccount {
    pub(crate) provider: Provider,
    pub(crate) account_id: String,
    /// Display name matching Settings > Accounts (`card_account_name`), or empty when unnamed.
    pub(crate) label: String,
}

/// Whether the conversation of a removed account's chat was kept apart (`apart.rs`), so it isn't
/// offered this computer's login, whose chats every account shares. The menu and the switch ask
/// the same.
pub(crate) fn stays(db: &Connection, registry: &Registry, session: &Value) -> Stays {
    super::apart::Moves::of(db, registry, session).map_or(Stays::Unclear, |moves| moves.stays())
}

/// What the answer of [`stays`] on a card was given for. A chat that is read all the time
/// would otherwise look through folders each time.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AskedFor {
    kept_apart: BTreeSet<String>,
    conversation: Value,
    path: Value,
}

const ASKED_AGAIN_AFTER: Duration = Duration::from_secs(10);

impl AskedFor {
    fn of(registry: &Registry, session: &Value) -> Self {
        Self {
            kept_apart: registry.kept_apart.clone(),
            conversation: session["runtimeSettings"]["agentSessionId"].clone(),
            path: session["runtimeSettings"]["agentSessionPath"].clone(),
        }
    }
}

/// [`stays`] with the answer the chat's card got a moment ago, and when that was asked.
fn stays_lately(db: &Connection, registry: &Registry, session: &Value) -> (Stays, Instant) {
    let id = |name: &str| session[name].as_str().unwrap_or_default();
    let known = CARDS.lock().ok().and_then(|cards| {
        let entry = cards.get(&key(id("projectId"), id("sessionId")))?;
        let current = bound_account_id(session) == Some(entry.account_id.as_str())
            && entry.asked.0 == AskedFor::of(registry, session)
            && entry.asked.1.elapsed() < ASKED_AGAIN_AFTER;
        current.then(|| (entry.stays.clone(), entry.asked.1))
    });
    // Never asked while the cards are locked: it reads the disk.
    known.unwrap_or_else(|| (stays(db, registry, session), Instant::now()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CardEntry {
    provider: Provider,
    account_id: String,
    label: String,
    has_other_accounts: bool,
    holding: bool,
    stays: Stays,
    asked: (AskedFor, Instant),
    is_acp: bool,
    detected_at: String,
}

fn bound_account_id(session: &Value) -> Option<&str> {
    session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

static CARDS: LazyLock<Mutex<HashMap<(String, String), CardEntry>>> =
    LazyLock::new(Default::default);

fn key(project_id: &str, session_id: &str) -> (String, String) {
    (project_id.to_string(), session_id.to_string())
}

/// Whether `session` is a Claude or Codex chat bound to a saved `accountId` that is no longer
/// registered in `registry.accounts`.
pub(crate) fn of_session(
    registry: &Registry,
    project: &Value,
    session: &Value,
) -> Option<RemovedAccount> {
    if session
        .pointer("/runtimeSettings/claudeCloud")
        .is_some_and(Value::is_object)
        || crate::agentbox::refuse_for_agentbox_session(session, "").is_err()
    {
        return None;
    }
    let provider = launch::provider(project, session)?;
    if launch::session_uses_own_login(provider, session) {
        return None;
    }
    let runtime = &session["runtimeSettings"];
    let account_id = runtime["accountId"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())?;
    if registry.accounts.iter().any(|a| a.id == account_id) {
        return None;
    }
    let slot = runtime["accountSlot"].as_str().unwrap_or("");
    let name = runtime["accountName"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let label = if !slot.trim().is_empty() || name.is_some() {
        crate::session_chat_notice::card_account_name(slot, name, None)
    } else {
        String::new()
    };
    Some(RemovedAccount {
        provider,
        account_id: account_id.to_string(),
        label,
    })
}

/// DB-backed lookup of [`of_session`] for one session row.
pub(crate) fn for_session(
    repository: &DomainRepository<'_>,
    session: &Value,
) -> Option<RemovedAccount> {
    let account_id = bound_account_id(session)?;
    let registry = store::read(repository.db).ok()?;
    if registry.accounts.iter().any(|a| a.id == account_id) {
        return None;
    }
    let project_id = session["projectId"].as_str()?;
    let project = repository.get_project(project_id).ok()??;
    of_session(&registry, &project, session)
}

/// [`stays`] for a waiting message; `None` when the chat's account wasn't removed.
pub(crate) fn waits_with(repository: &DomainRepository<'_>, session: &Value) -> Option<Stays> {
    for_session(repository, session)?;
    let registry = store::read(repository.db).ok()?;
    Some(stays_lately(repository.db, &registry, session).0)
}

/// True when `session` is bound to a removed account and no other usable saved account can take it
/// over on wake (per the 2026-10-24 decision in `wake_account.rs`). Waking would only fail with
/// `accountUnavailable`, so sends and the queue hold waiting messages until the user picks
/// "Use this computer's login" or another account.
pub(crate) fn blocks_without_replacement(
    repository: &DomainRepository<'_>,
    session: &Value,
) -> bool {
    let Some(account_id) = bound_account_id(session) else {
        return false;
    };
    let Ok(registry) = store::read(repository.db) else {
        return false;
    };
    if registry.accounts.iter().any(|a| a.id == account_id) {
        return false;
    }
    let Some(project_id) = session["projectId"].as_str() else {
        return false;
    };
    let Ok(Some(project)) = repository.get_project(project_id) else {
        return false;
    };
    if of_session(&registry, &project, session).is_none() {
        return false;
    }
    wake_account::rebind_target(repository, &project, session)
        .ok()
        .flatten()
        .is_none()
}

/// `AppState`-backed wrapper around [`blocks_without_replacement`].
pub(crate) fn blocks_without_replacement_for_state(state: &AppState, session: &Value) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    blocks_without_replacement(&repository, session)
}

fn has_other_accounts(registry: &Registry, provider: Provider) -> bool {
    registry
        .accounts
        .iter()
        .any(|account| account.provider == provider && !account.user_disabled)
}

fn notice_copy(
    removed: &RemovedAccount,
    stays: &Stays,
    other_accounts: bool,
    holding: bool,
) -> (String, String) {
    let title = if removed.label.is_empty() {
        "Account removed".to_string()
    } else {
        format!("{} was removed", removed.label)
    };
    let agent = removed.provider.label();
    let detail = match stays {
        Stays::WithRemoved if holding => format!(
                "This chat's {agent} account was removed from Ghostex and kept its chats apart, so this chat stays with it. Add the account again in Settings > Accounts to go on with it. Waiting messages stay queued until then."
        ),
        Stays::WithRemoved => format!(
                "This chat's {agent} account was removed from Ghostex and kept its chats apart, so this chat stays with it. It keeps running for now; add the account again in Settings > Accounts before it signs out or restarts."
        ),
        Stays::With(account) => format!(
            "This conversation belongs to {account}, which keeps its chats apart. Switch to it to go on."
        ),
        Stays::Unclear => {
            "This conversation belongs to an account that keeps its chats apart, so it can't go on with this computer's login or another account.".to_string()
        }
        Stays::No => match (holding, other_accounts) {
            (true, true) => format!(
                "This chat's {agent} account was removed from Ghostex. Use this computer's login, or switch to another account. Waiting messages stay queued until this chat can go on."
            ),
            (true, false) => format!(
                "This chat's {agent} account was removed from Ghostex. Use this computer's login to continue. Waiting messages stay queued until then."
            ),
            (false, true) => format!(
                "This chat's {agent} account was removed from Ghostex. It keeps running for now; use this computer's login, or switch to another account, before it signs out or restarts."
            ),
            (false, false) => format!(
                "This chat's {agent} account was removed from Ghostex. It keeps running for now; use this computer's login before it signs out or restarts."
            ),
        },
    };
    (title, detail)
}

fn card_actions(stays: &Stays, is_acp: bool) -> Vec<SessionChatTerminalNoticeAction> {
    if *stays != Stays::No {
        if is_acp {
            return Vec::new();
        }
        return vec![SessionChatTerminalNoticeAction {
            id: ACTION_KEPT_APART.to_string(),
            ..SessionChatTerminalNoticeAction::switch_to_terminal("Open terminal")
        }];
    }
    vec![use_own_login_action()]
}

fn use_own_login_action() -> SessionChatTerminalNoticeAction {
    SessionChatTerminalNoticeAction {
        id: ACTION_USE_OWN_LOGIN.to_string(),
        label: USE_OWN_LOGIN_LABEL.to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    }
}

fn build_notice(entry: &CardEntry) -> SessionChatTerminalNotice {
    let removed = RemovedAccount {
        provider: entry.provider,
        account_id: entry.account_id.clone(),
        label: entry.label.clone(),
    };
    let (title, detail) = notice_copy(
        &removed,
        &entry.stays,
        entry.has_other_accounts,
        entry.holding,
    );
    let mut notice = SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Watchdog,
        title,
    )
    .with_detail(detail)
    .with_actions(card_actions(&entry.stays, entry.is_acp))
    .with_input_blocking(false);
    notice.detected_at = entry.detected_at.clone();
    notice.passive_account_removed = true;
    notice.removed_account_stays = entry.stays.clone();
    notice
}

/// The removed-account card for `(project_id, session_id)`, read purely from memory so frames and
/// long-poll fingerprints never touch SQLite.
pub(crate) fn card(project_id: &str, session_id: &str) -> Option<SessionChatTerminalNotice> {
    CARDS
        .lock()
        .ok()?
        .get(&key(project_id, session_id))
        .map(build_notice)
}

/// Updates the in-memory removed-account card entry for `session`.
fn sync_session(db: &Connection, registry: &Registry, project: &Value, session: &Value) {
    let (Some(project_id), Some(session_id)) =
        (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    let lifecycle = crate::presentation::effective_lifecycle_state(session);
    let active = matches!(lifecycle.as_str(), "running" | "sleeping");
    let holding = lifecycle == "sleeping" || super::login_expired::holds_login_expired(session);
    let removed = active
        .then(|| of_session(registry, project, session))
        .flatten();
    let entry_key = key(project_id, session_id);
    let (stays, asked_at) = match &removed {
        Some(_) => stays_lately(db, registry, session),
        None => (Stays::No, Instant::now()),
    };
    let Ok(mut cards) = CARDS.lock() else {
        return;
    };
    match removed {
        Some(removed) => {
            let others = has_other_accounts(registry, removed.provider);
            let detected_at = cards
                .get(&entry_key)
                .filter(|prev| {
                    prev.provider == removed.provider
                        && prev.account_id == removed.account_id
                        && prev.label == removed.label
                })
                .map(|prev| prev.detected_at.clone())
                .unwrap_or_else(|| Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
            cards.insert(
                entry_key,
                CardEntry {
                    provider: removed.provider,
                    account_id: removed.account_id,
                    label: removed.label,
                    has_other_accounts: others,
                    holding,
                    stays,
                    asked: (AskedFor::of(registry, session), asked_at),
                    is_acp: crate::acp::session_is_acp(session),
                    detected_at,
                },
            );
        }
        None => {
            cards.remove(&entry_key);
        }
    }
}

/// Fast-path sync for hot read/detection loops: skips all SQLite project/account reads whenever
/// `session` carries no `accountId` (unbound, own-login, or non-account agent chats).
pub(crate) fn sync_session_if_bound(
    repository: &DomainRepository<'_>,
    project: Option<&Value>,
    session: &Value,
) {
    let (Some(project_id), Some(session_id)) =
        (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    let lifecycle = crate::presentation::effective_lifecycle_state(session);
    let active = matches!(lifecycle.as_str(), "running" | "sleeping");
    let Some(account_id) = active.then(|| bound_account_id(session)).flatten() else {
        if let Ok(mut cards) = CARDS.lock() {
            cards.remove(&key(project_id, session_id));
        }
        return;
    };
    let Ok(registry) = store::read(repository.db) else {
        return;
    };
    if registry.accounts.iter().any(|a| a.id == account_id) {
        if let Ok(mut cards) = CARDS.lock() {
            cards.remove(&key(project_id, session_id));
        }
        return;
    }
    let loaded_project;
    let project = match project {
        Some(project) => project,
        None => match repository.get_project(project_id) {
            Ok(Some(project)) => {
                loaded_project = project;
                &loaded_project
            }
            _ => return,
        },
    };
    sync_session(repository.db, &registry, project, session);
}

/// Syncs one session's removed-account card entry from SQLite.
pub(crate) fn sync_session_from_db(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) {
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        if let Ok(mut cards) = CARDS.lock() {
            cards.remove(&key(project_id, session_id));
        }
        return;
    };
    sync_session_if_bound(repository, None, &session);
}

/// Populates the in-memory removed-account card table on gxserver startup so open or sleeping
/// chats bound to a removed account show the card immediately.
pub(crate) fn restore(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let Ok(registry) = store::read(&db) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(mut stmt) = db.prepare(
        "SELECT projectId, sessionId FROM sessions \
         WHERE lifecycleState IN ('running', 'sleeping') \
           AND json_type(runtimeSettingsJson, '$.accountId') = 'text'",
    ) else {
        return;
    };
    let pairs: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let mut projects: HashMap<String, Value> = HashMap::new();
    for (project_id, session_id) in pairs {
        let project = if let Some(project) = projects.get(&project_id) {
            project.clone()
        } else if let Ok(Some(project)) = repository.get_project(&project_id) {
            projects.insert(project_id.clone(), project.clone());
            project
        } else {
            continue;
        };
        if let Ok(Some(session)) = repository.get_session(&project_id, &session_id) {
            sync_session(&db, &registry, &project, &session);
        }
    }
}

/// Refreshes cards and notifies followers for every running or sleeping session bound to
/// `account_id` after that account is removed or re-registered in Settings > Accounts.
pub(crate) fn on_accounts_changed(
    state: &AppState,
    repository: &DomainRepository<'_>,
    registry: &Registry,
    account_id: &str,
) {
    let Ok(mut stmt) = repository.db.prepare(
        "SELECT projectId, sessionId FROM sessions \
         WHERE lifecycleState IN ('running', 'sleeping') \
           AND json_extract(runtimeSettingsJson, '$.accountId') = ?1",
    ) else {
        return;
    };
    let pairs: Vec<(String, String)> = stmt
        .query_map([account_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let mut projects: HashMap<String, Value> = HashMap::new();
    for (project_id, session_id) in pairs {
        let project = if let Some(project) = projects.get(&project_id) {
            project.clone()
        } else if let Ok(Some(project)) = repository.get_project(&project_id) {
            projects.insert(project_id.clone(), project.clone());
            project
        } else {
            continue;
        };
        if let Ok(Some(session)) = repository.get_session(&project_id, &session_id) {
            sync_session(repository.db, registry, &project, &session);
            crate::session_chat_options::forget_session_chat_options(
                state,
                &project_id,
                &session_id,
            );
            let _ = endpoint::publish(state, repository, &session);
            crate::session_chat_options::session_chat_terminal_notice_publisher(
                state,
                &project_id,
                &session_id,
            )();
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                state,
                &project_id,
                &session_id,
            );
            crate::session_chat_follower::reread_unfollowed_session_chat(
                state,
                &project_id,
                &session_id,
            );
        }
    }
    // Also refresh `has_other_accounts` on any existing removed-account cards of the same provider.
    if let Ok(mut cards) = CARDS.lock() {
        for entry in cards.values_mut() {
            entry.has_other_accounts = has_other_accounts(registry, entry.provider);
        }
    }
}

/// Rewrites a sign-in, missing-login, disabled-account or start-failure notice on a session whose
/// saved account was removed into the removed-account card with "Use this computer's login".
/// Returns `true` when it handled the notice.
pub(crate) fn decorate_notice_in(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    notice: &mut SessionChatTerminalNotice,
) -> bool {
    if !notice.sign_in_error()
        && !notice.missing_login()
        && !notice.account_disabled()
        && !notice.start_failed()
        && !notice.account_removed()
    {
        return false;
    }
    let (Ok(Some(project)), Ok(Some(session))) = (
        repository.get_project(project_id),
        repository.get_session(project_id, session_id),
    ) else {
        return false;
    };
    let Ok(registry) = store::read(repository.db) else {
        return false;
    };
    sync_session(repository.db, &registry, &project, &session);
    let Some(removed) = of_session(&registry, &project, &session) else {
        return false;
    };
    let others = has_other_accounts(&registry, removed.provider);
    let (stays, _) = stays_lately(repository.db, &registry, &session);
    let (title, detail) = notice_copy(&removed, &stays, others, true);
    notice.kind = SESSION_CHAT_NOTICE_LOGIN_EXPIRED.to_string();
    notice.severity = SessionChatTerminalNoticeSeverity::Error;
    notice.title = title;
    notice.detail = Some(detail);
    notice.sign_in = None;
    notice.passive_account_removed = false;
    notice.removed_account_stays = stays.clone();
    let is_acp = crate::acp::session_is_acp(&session);
    notice.actions.retain(|action| {
        action.kind == SessionChatTerminalNoticeActionKind::SwitchToTerminal && !is_acp
    });
    if stays != Stays::No {
        notice.actions = card_actions(&stays, is_acp);
    } else {
        notice.actions.insert(0, use_own_login_action());
    }
    *notice = std::mem::replace(
        notice,
        SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            "",
        ),
    )
    .with_input_blocking(false);
    true
}

/// Handles a click on the card's "Use this computer's login" button (`restartAgent` with
/// `actionId: "useOwnLogin"`). Caller gating (`is_users_own_caller`) is enforced in `answer_http.rs`.
pub(crate) async fn answer_use_own_login(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, "useOwnLogin")?;
    let owned = state.clone();
    let pid = target.project_id;
    let sid = target.session_id;
    tokio::task::spawn_blocking(move || {
        let mut request = Map::new();
        request.insert("operation".into(), json!("select"));
        request.insert("projectId".into(), json!(pid));
        request.insert("sessionId".into(), json!(sid));
        request.insert("useOwnLogin".into(), json!(true));
        request.insert(super::usage_only::USER_ASKED.into(), json!(true));
        endpoint::dispatch(&owned, &request).map(|_| ())
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: error.to_string(),
    })??;
    Ok(())
}

#[cfg(test)]
pub(crate) fn clear_cards_for_test() {
    if let Ok(mut cards) = CARDS.lock() {
        cards.clear();
    }
}
