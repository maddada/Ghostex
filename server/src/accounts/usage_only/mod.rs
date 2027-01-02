//! Usage-only accounts: Cursor and Copilot logins Ghostex signs in to itself, and the Antigravity and
//! Grok Build CLIs signed in on this computer, only to show their usage beside the Claude and Codex
//! accounts (Settings > Accounts, the sidebar meters, the phone).
//!
//! CDXC:AgentProviders 2026-11-05 DECISION:
//! User picked "Usage only for now" for Cursor (Q1336) and asked: "lets do gemini and copilot usage also ... just to show usage". These accounts never run, switch or pick a session, so they are kept apart from the Claude and Codex registry (`model::Provider`, which every launch and switch rule reads) and answered under their own `usageAccounts` key, which the launcher, the switch menus and the new-thread picker never read.
//! Since 2026-12-14 (Q1508, cli_login.rs) Grok Build, Copilot and Antigravity are their own CLI's one login per computer, which Add account signs in when it is signed out and which their sessions run on; the entries stay out of the Claude and Codex registry and still never switch a session.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/accounts/ (Settings), apps/desktop/src/app/titlebar/account_usage.rs (the sidebar meters), apps/mobile/app/src/chat/native/composer/AccountsPanel.tsx (the phone).

mod antigravity;
mod cli_login;
mod copilot;
mod cursor;
pub(crate) mod grok;
mod http;
mod retire;
mod sealed;
mod signin;
mod store;

pub(crate) use antigravity::account_scope as antigravity_account_scope;
pub(crate) use antigravity::run_status_line_hook as run_antigravity_status_line_hook;
pub(crate) use antigravity::STATUS_LINE_COMMAND as ANTIGRAVITY_STATUS_LINE_COMMAND;
pub(crate) use retire::retire_usage_accounts;
pub(crate) use sealed::sync_sealed_usage_accounts_at_startup;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::model::UsageWindow;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub(crate) enum UsageProvider {
    Cursor,
    /// Retired 2026-11-26: only read so a saved Gemini account can be removed
    /// (retire.rs); it is never listed, read or signed in to.
    Gemini,
    Copilot,
    Antigravity,
    /// The Grok Build CLI signed in on this computer (grok.rs).
    Grok,
}

impl UsageProvider {
    fn id(self) -> &'static str {
        match self {
            Self::Cursor => "cursor",
            Self::Gemini => "gemini",
            Self::Copilot => "copilot",
            Self::Antigravity => "antigravity",
            Self::Grok => "grok",
        }
    }
    fn parse(text: &str) -> Option<Self> {
        match text {
            "cursor" => Some(Self::Cursor),
            "copilot" => Some(Self::Copilot),
            "antigravity" => Some(Self::Antigravity),
            "grok" => Some(Self::Grok),
            _ => None,
        }
    }
}

fn account_id(provider: UsageProvider, identity: &str) -> String {
    format!(
        "{}-{}",
        provider.id(),
        hex::encode(Sha256::digest(identity.as_bytes()))
    )
}

/// How many usage-only accounts there are per provider (`cursor`, `antigravity`, `copilot`), for the
/// anonymous daily snapshot (telemetry/settings_snapshot.rs). `None` when the file can't be read.
pub(crate) fn provider_counts(paths: &GxserverPaths) -> Option<Vec<(&'static str, usize)>> {
    let accounts = store::read(paths).ok()?;
    Some(
        [
            UsageProvider::Cursor,
            UsageProvider::Antigravity,
            UsageProvider::Copilot,
        ]
        .into_iter()
        .map(|provider| {
            let count = accounts
                .iter()
                .filter(|account| account.provider == provider)
                .count();
            (provider.id(), count)
        })
        .collect(),
    )
}

/// Whether an account id is one of these accounts' (they are named after their provider).
pub(crate) fn owns_id(id: &str) -> bool {
    ["cursor-", "gemini-", "copilot-", "antigravity-", "grok-"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

/// One labelled value under an account's usage bars ("Extra usage · $4.20 of $20.00").
#[derive(Clone, Serialize)]
pub(crate) struct Detail {
    label: String,
    value: String,
}

impl Detail {
    fn new(label: &str, value: String) -> Self {
        Self {
            label: label.to_string(),
            value,
        }
    }
}

/// A usage read's result.
pub(crate) struct Reading {
    usage: Vec<UsageWindow>,
    plan: Option<String>,
    details: Vec<Detail>,
}

/// The last reading of an account, or why there is none.
#[derive(Clone)]
struct Cached {
    status: &'static str,
    usage: Vec<UsageWindow>,
    plan: Option<String>,
    details: Vec<Detail>,
    error: Option<String>,
    /// What the CLI itself said when it stopped, shown only under Details.
    error_detail: Option<String>,
    /// When `usage` was read (it stays shown, marked stale, after a failed read).
    updated_at: Option<String>,
    fetched_at: Instant,
}

fn readings() -> &'static Mutex<HashMap<String, Cached>> {
    static READINGS: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
    READINGS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn reading(id: &str) -> Option<Cached> {
    readings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .cloned()
}

/// Keeps `reading` as the account's fresh reading, read just now by its sign-in.
fn fresh_reading(reading: Reading) -> Cached {
    Cached {
        status: "ready",
        usage: reading.usage,
        plan: reading.plan,
        details: reading.details,
        error: None,
        error_detail: None,
        updated_at: Some(chrono::Utc::now().to_rfc3339()),
        fetched_at: Instant::now(),
    }
}

fn keep_reading(id: &str, cached: Cached) {
    readings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_string(), cached);
}

fn forget_reading(id: &str) {
    readings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
}

/// The accounts being read right now, so a slow provider is never read twice at once.
fn reading_now() -> &'static Mutex<std::collections::HashSet<String>> {
    static NOW: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    NOW.get_or_init(Default::default)
}

/// Per-provider add/remove counter for usage-only accounts, bumped only under `store::lock()` on
/// a successful add or remove. Captured at `signin::start` so an in-flight Add cannot survive a
/// concurrent add+remove and recreate a deleted login, while a fresh Add after removal succeeds.
fn provider_membership_epochs() -> &'static Mutex<HashMap<UsageProvider, u64>> {
    static EPOCHS: OnceLock<Mutex<HashMap<UsageProvider, u64>>> = OnceLock::new();
    EPOCHS.get_or_init(Default::default)
}

pub(super) fn provider_membership_epoch(provider: UsageProvider) -> u64 {
    provider_membership_epochs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&provider)
        .copied()
        .unwrap_or(0)
}

pub(super) fn bump_provider_membership(provider: UsageProvider) -> u64 {
    let mut guard = provider_membership_epochs()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let entry = guard.entry(provider).or_insert(0);
    *entry = entry.wrapping_add(1);
    *entry
}

/// A reading is refreshed after two minutes, like the Claude and Codex usage; Antigravity's, which
/// starts agy, after an hour, or a minute for ten minutes after Switch or Sign in (antigravity.rs).
fn fresh_for(provider: UsageProvider) -> Duration {
    match provider {
        UsageProvider::Antigravity => antigravity::fresh_for(),
        _ => Duration::from_secs(120),
    }
}

/// The flag `/api/agentAccounts` sets on every request (server/src/server/accounts_http.rs): true
/// when one of the user's own devices asked, false for an agent's token. Whatever a client sends
/// under this key is overwritten there.
pub(crate) const USER_ASKED: &str = "gxUserAsked";

/// The flag `/api/agentAccounts` sets on every request: true when a paired phone asked, which
/// Switch Google account keeps out (agent_sign_in.rs `hide_switch_from_phone`). Whatever a client
/// sends under this key is overwritten there.
pub(crate) const ON_PHONE: &str = "gxOnPhone";

/// Whether any window in `cached` had usage whose reset time has passed since it was last read, so
/// a stale pre-reset percentage does not linger for up to an hour after the window cleared.
fn reset_passed(cached: &Cached) -> bool {
    let Some(updated_at) = cached
        .updated_at
        .as_deref()
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.with_timezone(&chrono::Utc))
    else {
        return false;
    };
    let now = chrono::Utc::now();
    cached.usage.iter().any(|window| {
        window.used_percent > 0.0
            && window
                .resets_at
                .as_deref()
                .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
                .map(|at| at.with_timezone(&chrono::Utc))
                .is_some_and(|reset| updated_at < reset && reset <= now)
    })
}

/// Whether an account may be read again right now when asked (Refresh): agy at most once a
/// minute when the user asked, and on its normal freshness (an hour) when an agent did.
///
/// CDXC:AgentProviders 2026-11-29 DECISION:
/// The Arch PM, for the user, on Fable's security review (item 7): reads started by agents (`ghostex accounts --refresh`, `readUsageNow` from an agent's token) keep the normal freshness for Antigravity; only the user's own Refresh reads at once. Frequent automated agy starts are what Google may flag.
fn may_read_again(provider: UsageProvider, cached: &Cached, user_asked: bool) -> bool {
    if provider != UsageProvider::Antigravity {
        return true;
    }
    let floor = if user_asked {
        antigravity::AT_MOST_EVERY
    } else {
        fresh_for(provider)
    };
    cached.fetched_at.elapsed() >= floor
}

/// Snapshots saved accounts alongside each account's monotonic epoch under one `store::lock()`
/// acquisition, so a concurrent sign-in or removal cannot slip between reading credentials and
/// capturing the epoch fence.
fn snapshot_accounts_with_epochs(paths: &GxserverPaths) -> Vec<(store::UsageAccount, u64)> {
    let _lock = store::lock();
    store::read(paths)
        .unwrap_or_default()
        .into_iter()
        .map(|account| {
            let epoch = crate::accounts::epoch::current(&account.id);
            (account, epoch)
        })
        .collect()
}

/// Reads one account's usage, saves renewed tokens/identities and keeps the result only if
/// `started_epoch` (captured atomically with `account` under `store::lock()`) is still current.
fn refresh(paths: &GxserverPaths, account: &store::UsageAccount, started_epoch: u64) {
    if !reading_now()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(account.id.clone())
    {
        return;
    }
    match account.provider {
        UsageProvider::Antigravity => antigravity::refresh(paths, account),
        UsageProvider::Cursor => publish_fenced(
            paths,
            account,
            started_epoch,
            cursor::read(account).map(|(r, c)| (r, c, None)),
        ),
        UsageProvider::Copilot => publish_fenced(
            paths,
            account,
            started_epoch,
            copilot::read(account).map(|(r, c)| (r, c, None)),
        ),
        UsageProvider::Grok => publish_fenced(paths, account, started_epoch, grok::read(account)),
        UsageProvider::Gemini => publish_fenced(
            paths,
            account,
            started_epoch,
            Err(http::Failure::Unavailable(retire::RETIRED.to_string())),
        ),
    }
    reading_now()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&account.id);
}

/// Commits renewed credentials, probed Grok identities, and cached readings under `store::lock()`
/// iff `started` is still the current epoch for `account.id`. Follows the strict lock order:
/// `antigravity::login_generation() -> store::lock() -> epoch::table() -> readings()`.
fn publish_fenced(
    paths: &GxserverPaths,
    account: &store::UsageAccount,
    started: u64,
    result: Result<(Reading, Option<store::Credential>, Option<(String, String)>), http::Failure>,
) {
    let _lock = store::lock();
    if !crate::accounts::epoch::is_current(&account.id, started) {
        return;
    }
    let result = match result {
        Ok((reading, renewed, grok_identity)) => {
            if let Some((name, email)) = grok_identity {
                if store::update_unlocked(paths, &account.id, |saved| {
                    grok::sync_identity(saved, &name, &email);
                })
                .is_err()
                {
                    publish_unlocked(
                        paths,
                        account,
                        Err(http::Failure::Unavailable(
                            "Ghostex couldn't update the Grok Build account.".into(),
                        )),
                    );
                    return;
                }
            }
            Ok((reading, renewed))
        }
        Err(failure) => Err(failure),
    };
    publish_unlocked(paths, account, result);
}

fn publish(
    paths: &GxserverPaths,
    account: &store::UsageAccount,
    result: Result<(Reading, Option<store::Credential>), http::Failure>,
) {
    let _lock = store::lock();
    publish_unlocked(paths, account, result);
}

fn publish_unlocked(
    paths: &GxserverPaths,
    account: &store::UsageAccount,
    result: Result<(Reading, Option<store::Credential>), http::Failure>,
) {
    // The CLI login can change outside Ghostex. On a failed read there is
    // no evidence that an old Antigravity quota still belongs to this login.
    let previous = (account.provider != UsageProvider::Antigravity)
        .then(|| reading(&account.id))
        .flatten();
    let cached = match result {
        Ok((reading, renewed)) => {
            if let Some(credential) = renewed {
                let _ = store::update_unlocked(paths, &account.id, |saved| {
                    saved.credential = credential;
                });
            }
            fresh_reading(reading)
        }
        Err(http::Failure::FileLogin) => antigravity::file_login_reading(),
        Err(failure) => {
            let expired = matches!(
                failure,
                http::Failure::SignInExpired | http::Failure::NeedsSignIn(_)
            );
            let previous = previous.filter(|_| !expired);
            Cached {
                status: if expired {
                    "loginRequired"
                } else {
                    "unavailable"
                },
                usage: previous
                    .as_ref()
                    .map(|p| p.usage.clone())
                    .unwrap_or_default(),
                plan: previous.as_ref().and_then(|p| p.plan.clone()),
                details: previous
                    .as_ref()
                    .map(|p| p.details.clone())
                    .unwrap_or_default(),
                error: Some(failure.message()),
                error_detail: failure.said(),
                updated_at: previous.and_then(|p| p.updated_at),
                fetched_at: Instant::now(),
            }
        }
    };
    readings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(account.id.clone(), cached);
}

/// How a read waits for usage.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    /// Answer from what is kept, reading stale accounts in the background.
    Never,
    /// Read accounts never read yet before answering (Settings opening).
    FirstRead,
    /// Read every account again before answering (Settings' Refresh).
    Always,
}

/// The usage-only providers this computer's Settings > Accounts > Add account offers, in its order
/// (the desktop's `offered_usage_providers`): `usageProvidersOffered` in the `list` answer.
///
/// CDXC:AgentProviders 2026-12-02 DECISION:
/// User (Q248, "Yes, for new enough computers"): the phone's Accounts screen shows the Antigravity logo and its "add it in Ghostex on your computer" pointer for a Windows computer only when that computer offers Antigravity in Add account. The phone takes the offer from this list instead of guessing from the computer's system or version; a computer that does not send it (older than this) keeps the phone's old rule, Antigravity on macOS and Linux only.
/// SEE-ALSO: apps/mobile/app/src/accounts/AccountsScreen.tsx (`offeredUsageProviders`), apps/desktop/src/app/window/settings_modal/tabs/accounts/manager.rs (`offered_usage_providers`).
pub(crate) fn offered_here() -> Vec<&'static str> {
    [
        UsageProvider::Grok,
        UsageProvider::Cursor,
        UsageProvider::Antigravity,
        UsageProvider::Copilot,
    ]
    .into_iter()
    .filter(|provider| *provider != UsageProvider::Antigravity || antigravity::supported_here())
    .map(UsageProvider::id)
    .collect()
}

/// The saved accounts that are shown at all, each with its epoch.
fn listed(paths: &GxserverPaths) -> Vec<(store::UsageAccount, u64)> {
    let grok_accounts = super::grok_homes::Homes::of(paths).in_use();
    snapshot_accounts_with_epochs(paths)
        .into_iter()
        .filter(|(account, _)| !retire::is_retired(account.provider))
        // This computer's own Grok sign-in is account 1 of the accounts then (grok_homes.rs).
        .filter(|(account, _)| account.provider != UsageProvider::Grok || !grok_accounts)
        .filter(|(account, _)| {
            account.provider != UsageProvider::Antigravity || antigravity::supported_here()
        })
        .collect()
}

fn status(account: &store::UsageAccount, cached: Option<&Cached>) -> &'static str {
    if account.user_disabled {
        "disabled"
    } else {
        cached.map_or("loading", |cached| cached.status)
    }
}

/// What [`rows`] says of how these accounts stand, and not whose they are (`accounts/shape.rs`). It
/// has none of them read.
pub(super) fn states(paths: &GxserverPaths) -> Vec<Value> {
    let state = |(account, _): (store::UsageAccount, u64)| {
        json!({
            "provider": account.provider,
            "usageOnly": true,
            "registered": true,
            "userDisabled": account.user_disabled,
            "status": status(&account, reading(&account.id).as_ref()),
        })
    };
    listed(paths).into_iter().map(state).collect()
}

/// Whether a usage window says something about `model` of `provider`: one without a name of its own
/// counts for every model, a named one for the models it names. Antigravity's without a name are
/// Gemini's, and its Claude and GPT models share the one named "Claude/GPT" (antigravity.rs).
pub(crate) fn window_counts(provider: &str, window: Option<&str>, model: &str) -> bool {
    let model = model.to_lowercase();
    let names = |window: &str| {
        let window = window.to_lowercase();
        let mut parts = window.split('/').map(str::trim);
        parts.any(|part| !part.is_empty() && model.contains(part))
    };
    match window.map(str::trim).filter(|window| !window.is_empty()) {
        Some(window) => names(window),
        None => provider != "antigravity" || !names("Claude/GPT"),
    }
}

/// The rows for `usageAccounts`. `sidebar_only` keeps the accounts shown in the sidebar.
pub(crate) fn rows(
    paths: &GxserverPaths,
    sidebar_only: bool,
    wait: Wait,
    user_asked: bool,
) -> Vec<Value> {
    let snapshotted = listed(paths);
    let active: Vec<_> = snapshotted
        .iter()
        .filter(|(account, _)| {
            !account.user_disabled && (!sidebar_only || account.show_in_titlebar)
        })
        .cloned()
        .collect();
    let accounts: Vec<_> = snapshotted
        .into_iter()
        .map(|(account, _)| account)
        .collect();
    let mut now = Vec::new();
    let mut later = Vec::new();
    let mut refresh_errors: HashMap<String, String> = HashMap::new();
    for (account, started_epoch) in active {
        match reading(&account.id) {
            None if wait != Wait::Never => now.push((account, started_epoch)),
            Some(cached)
                if wait == Wait::Always
                    && may_read_again(account.provider, &cached, user_asked) =>
            {
                now.push((account, started_epoch))
            }
            Some(cached) if wait == Wait::Always => {
                if account.provider == UsageProvider::Antigravity {
                    let message = if user_asked {
                        let wait_secs = antigravity::AT_MOST_EVERY
                            .saturating_sub(cached.fetched_at.elapsed())
                            .as_secs()
                            .max(1);
                        format!(
                            "Antigravity was just read. Wait {wait_secs}s before refreshing again."
                        )
                    } else {
                        "Antigravity is read on its hourly schedule for agent requests; use Refresh in Ghostex to read it sooner.".to_string()
                    };
                    refresh_errors.insert(account.id.clone(), message);
                }
            }
            Some(cached)
                if cached.fetched_at.elapsed() < fresh_for(account.provider)
                    && !(reset_passed(&cached)
                        && (account.provider != UsageProvider::Antigravity
                            || cached.fetched_at.elapsed() >= antigravity::AT_MOST_EVERY)) => {}
            _ => later.push((account, started_epoch)),
        }
    }
    if !now.is_empty() {
        let threads: Vec<_> = now
            .into_iter()
            .map(|(account, started_epoch)| {
                let paths = paths.clone();
                std::thread::spawn(move || refresh(&paths, &account, started_epoch))
            })
            .collect();
        for thread in threads {
            let _ = thread.join();
        }
    }
    for (account, started_epoch) in later {
        let paths = paths.clone();
        std::thread::spawn(move || refresh(&paths, &account, started_epoch));
    }
    // A read may update the account it found (Antigravity or Grok Build), so
    // the names and emails are read again after the reads above, not from before them.
    // Take the identity and quota from the same side of an Antigravity switch.
    let _login = antigravity::login_generation();
    let identities: std::collections::HashMap<String, (String, String)> = {
        let _lock = store::lock();
        store::read(paths)
            .unwrap_or_default()
            .into_iter()
            .map(|account| (account.id, (account.name, account.email)))
            .collect()
    };
    accounts
        .iter()
        .filter(|account| !sidebar_only || (account.show_in_titlebar && !account.user_disabled))
        .map(|account| {
            let cached = (!account.user_disabled)
                .then(|| reading(&account.id))
                .flatten();
            let (raw_name, email) = identities
                .get(&account.id)
                .map(|(name, email)| (name.as_str(), email.as_str()))
                .unwrap_or((account.name.as_str(), account.email.as_str()));
            let name = if account.provider == UsageProvider::Antigravity {
                antigravity::display_name(raw_name, email)
            } else if account.provider == UsageProvider::Grok && raw_name.trim().is_empty() {
                grok::display_name(email, "")
            } else {
                raw_name.to_string()
            };
            json!({
                "id": account.id,
                "provider": account.provider,
                "usageOnly": true,
                "registered": true,
                "name": name,
                "email": email,
                "showInTitlebar": account.show_in_titlebar && !account.user_disabled,
                "userDisabled": account.user_disabled,
                "status": status(account, cached.as_ref()),
                "usage": cached.as_ref().map(|c| c.usage.clone()).unwrap_or_default(),
                "plan": cached.as_ref().and_then(|c| c.plan.clone()),
                "details": cached.as_ref().map(|c| c.details.clone()).unwrap_or_default(),
                "usageError": cached.as_ref().and_then(|c| c.error.clone()),
                "usageErrorDetail": cached.as_ref().and_then(|c| c.error_detail.clone()),
                "usageUpdatedAt": cached.as_ref().and_then(|c| c.updated_at.clone()),
                "usageStale": cached.as_ref().is_some_and(|c| c.status != "ready" && !c.usage.is_empty()),
                "refreshError": refresh_errors.get(&account.id).cloned(),
                // The owner's paired phone may sign this Antigravity in (Q230, accounts_http.rs);
                // a phone that doesn't see this keeps "Sign in again in Ghostex on <computer>".
                "signInFromPhone": account.provider == UsageProvider::Antigravity,
            })
        })
        .collect()
}

/// What an accounts operation meant for these accounts.
pub(crate) enum Handled {
    /// Not about a usage-only account.
    NotMine,
    /// The answer to send as it is (a sign-in's job).
    Answer(Value),
    /// An account changed: answer with the accounts list.
    Changed,
}

fn field<'a>(params: &'a Map<String, Value>, key: &str) -> Result<&'a str, DomainStateError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty() && text.len() < 4096)
        .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required")))
}

fn io_error(error: std::io::Error) -> DomainStateError {
    super::store::error(error)
}

/// The sign-in operations, and the account edits Settings sends for a usage-only account's id.
pub(crate) fn handle(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Handled, DomainStateError> {
    let operation = field(params, "operation")?;
    if operation == "usageSignInStart" {
        let named = field(params, "provider")?;
        if named == "gemini" {
            return Err(DomainStateError::bad_request(retire::RETIRED));
        }
        let provider = UsageProvider::parse(named)
            .ok_or_else(|| DomainStateError::bad_request("Unknown provider."))?;
        let again = params
            .get("accountId")
            .and_then(Value::as_str)
            .map(str::to_string);
        // One Cursor and one Copilot account per computer (Q1508, cli_login.rs); entries saved
        // before that stay. Grok Build and Antigravity have one identity per computer anyway.
        if again.is_none() && matches!(provider, UsageProvider::Cursor | UsageProvider::Copilot) {
            if cli_login::saved_entry(paths, provider).is_some() {
                let label = if provider == UsageProvider::Cursor {
                    "Cursor"
                } else {
                    "Copilot"
                };
                return Err(DomainStateError::bad_request(format!(
                    "{label} is already added on this computer. To use another {label} account, remove this one first."
                )));
            }
        }
        let job = signin::start(paths, provider, field(params, "owner")?, again)?;
        return Ok(Handled::Answer(json!({ "usageSignIn": job })));
    }
    if let Some(answer) = cli_login::handle(paths, operation, params) {
        return answer.map(Handled::Answer);
    }
    if operation.starts_with("usageSignIn") {
        let job = signin::operate(
            operation,
            field(params, "jobId")?,
            field(params, "owner")?,
            params.get("input").and_then(Value::as_str),
        )?;
        return Ok(Handled::Answer(json!({ "usageSignIn": job })));
    }
    // Only an Antigravity entry that exists may be switched: any other id (a Cursor or Claude one,
    // or one that was never saved) is refused here instead of reaching another handler.
    let on_phone = params.get(ON_PHONE).and_then(Value::as_bool) != Some(false);
    let for_caller = |mut sign_in: Value| {
        if on_phone {
            crate::agent_sign_in::hide_switch_from_phone(&mut sign_in);
        }
        sign_in
    };
    if matches!(operation, "switchAntigravityAccount" | "signInAntigravity") {
        let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
        let sign_in = for_caller(antigravity::switch_account(
            paths,
            id,
            operation == "switchAntigravityAccount",
            on_phone,
        )?);
        return Ok(Handled::Answer(
            json!({ "ok": true, "antigravitySignIn": sign_in }),
        ));
    }
    // The Antigravity sign-in Settings > Accounts shows (on the computer and the paired phone),
    // and its Cancel: one sign-in per computer, so this is also a chat's or setup's.
    if operation == "antigravitySignInStatus" {
        let home = crate::resume_lookup::home_dir();
        return Ok(Handled::Answer(json!({
            "antigravitySignIn": for_caller(crate::agent_sign_in::antigravity_settings_state(&home)),
        })));
    }
    if operation == "cancelAntigravitySignIn" {
        crate::agent_sign_in::cancel_antigravity(on_phone)
            .map_err(DomainStateError::bad_request)?;
        let home = crate::resume_lookup::home_dir();
        return Ok(Handled::Answer(json!({
            "antigravitySignIn": for_caller(crate::agent_sign_in::antigravity_settings_state(&home)),
        })));
    }
    let Some(id) = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| owns_id(id))
    else {
        return Ok(Handled::NotMine);
    };
    let found = match operation {
        "setTitlebar" => {
            let shown = params.get("shown").and_then(Value::as_bool).unwrap_or(true);
            store::update(paths, id, |account| account.show_in_titlebar = shown)
        }
        "setEnabled" => {
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut generation = id
                .starts_with("antigravity-")
                .then(antigravity::login_generation);
            let _lock = store::lock();
            let saved =
                store::update_unlocked(paths, id, |account| account.user_disabled = !enabled)
                    .map_err(io_error)?;
            if saved {
                if let Some(current) = generation.as_mut() {
                    **current = current.wrapping_add(1);
                }
                crate::accounts::epoch::bump(id);
                forget_reading(id);
            }
            Ok(saved)
        }
        "update" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty() && name.len() < 120)
                .map(str::to_string);
            store::update(paths, id, |account| {
                if let Some(name) = name {
                    account.name = name;
                }
            })
        }
        // The usage popup's Refresh (Q187): the Antigravity entry is read again now, unless it was
        // read less than a minute ago.
        "readUsageNow" => {
            let (account, started_epoch) = {
                let _lock = store::lock();
                let found = store::read(paths)
                    .map_err(io_error)?
                    .into_iter()
                    .find(|account| account.id == id);
                match found {
                    Some(account) => {
                        let epoch = crate::accounts::epoch::current(&account.id);
                        (account, epoch)
                    }
                    None => return Err(DomainStateError::not_found("Account not found.")),
                }
            };
            if account.user_disabled {
                return Ok(Handled::Answer(json!({
                    "ok": false,
                    "source": "usage",
                    "message": "This account is turned off in Settings > Accounts.",
                })));
            }
            if retire::is_retired(account.provider) {
                return Ok(Handled::Answer(json!({
                    "ok": false,
                    "source": "usage",
                    "message": retire::RETIRED,
                })));
            }
            let user_asked = params.get(USER_ASKED).and_then(Value::as_bool) == Some(true);
            let existing = reading(&account.id);
            let again = existing
                .as_ref()
                .is_none_or(|cached| may_read_again(account.provider, cached, user_asked));
            if !again {
                let message = if account.provider == UsageProvider::Antigravity {
                    if user_asked {
                        let wait_secs = existing
                            .as_ref()
                            .map(|cached| {
                                antigravity::AT_MOST_EVERY
                                    .saturating_sub(cached.fetched_at.elapsed())
                                    .as_secs()
                                    .max(1)
                            })
                            .unwrap_or(60);
                        format!(
                            "Antigravity was just read. Wait {wait_secs}s before refreshing again."
                        )
                    } else {
                        "Antigravity is read on its hourly schedule for agent requests; use Refresh in Ghostex to read it sooner."
                            .to_string()
                    }
                } else {
                    "This account was just read. Try again in a moment.".to_string()
                };
                return Ok(Handled::Answer(json!({
                    "ok": false,
                    "source": "usage",
                    "message": message,
                })));
            }
            refresh(paths, &account, started_epoch);
            let current = reading(&account.id);
            let message = match current {
                Some(cached) => cached.error,
                None => Some("Could not read this account's usage right now.".to_string()),
            };
            return Ok(Handled::Answer(json!({
                "ok": message.is_none(),
                "source": "usage",
                "message": message,
            })));
        }
        "remove" => {
            let mut generation = antigravity::login_generation();
            let (removed, antigravity) = {
                let _lock = store::lock();
                let mut accounts = store::read(paths).map_err(io_error)?;
                let removed_provider = accounts
                    .iter()
                    .find(|account| account.id == id)
                    .map(|account| account.provider);
                let antigravity = removed_provider == Some(UsageProvider::Antigravity);
                accounts.retain(|account| account.id != id);
                store::write(paths, &accounts).map_err(io_error)?;
                if let Some(provider) = removed_provider {
                    bump_provider_membership(provider);
                }
                if antigravity {
                    *generation = generation.wrapping_add(1);
                }
                crate::accounts::epoch::bump(id);
                forget_reading(id);
                (removed_provider.is_some(), antigravity)
            };
            drop(generation);
            // Fable's review, item 10: the folder its reads used goes with the entry. Outside the
            // store lock: it waits for a read in progress (up to 45 s), and every accounts listing
            // takes that lock.
            if antigravity {
                antigravity::forget_folder(paths);
            }
            Ok(removed)
        }
        _ => {
            return Err(DomainStateError::bad_request(
                "That can't be done to a usage-only account.",
            ))
        }
    }
    .map_err(io_error)?;
    if !found {
        return Err(DomainStateError::not_found("Account not found."));
    }
    Ok(Handled::Changed)
}

#[cfg(test)]
mod epoch_fence_tests {
    use super::*;

    fn cursor_signed_in(identity: &str, token: &str, email: &str) -> signin::SignedIn {
        signin::SignedIn {
            identity: identity.into(),
            name: "CursorUser".into(),
            email: email.into(),
            credential: store::Credential {
                access_token: token.into(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn stale_refresh_cannot_overwrite_credentials_identity_or_readings_and_concurrent_signins_are_fenced(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(dir.path().to_owned()));
        let empty_epochs = HashMap::new();
        let start_membership = provider_membership_epoch(UsageProvider::Cursor);

        // Two windows start Add (`again = None`) concurrently when no Cursor account exists yet.
        let id = signin::save(
            &paths,
            UsageProvider::Cursor,
            None,
            &empty_epochs,
            start_membership,
            cursor_signed_in("user-p3-race", "token-v1", "initial@example.com"),
            None,
            None,
        )
        .unwrap();

        // Window B finishing concurrent Add with a DIFFERENT Cursor identity violates one-per-computer
        // and is rejected under `store::lock()`.
        let concurrent_other_identity = signin::save(
            &paths,
            UsageProvider::Cursor,
            None,
            &empty_epochs,
            start_membership,
            cursor_signed_in("user-p3-other", "token-other", "other@example.com"),
            None,
            None,
        );
        assert!(concurrent_other_identity.is_err());

        // Window B's concurrent same-ID Add (`again = None`, captured before Window A saved) must
        // not overwrite Window A's newly added same-ID login.
        let concurrent_add = signin::save(
            &paths,
            UsageProvider::Cursor,
            None,
            &empty_epochs,
            start_membership,
            cursor_signed_in("user-p3-race", "token-stale-add", "stale-add@example.com"),
            None,
            None,
        );
        assert!(concurrent_add.is_err());

        let snap = snapshot_accounts_with_epochs(&paths);
        let (old_account, old_epoch) = snap
            .into_iter()
            .find(|(a, _)| a.id == id)
            .expect("saved account");
        let mut reconnect_epochs = HashMap::new();
        reconnect_epochs.insert(id.clone(), old_epoch);
        let post_add_membership = provider_membership_epoch(UsageProvider::Cursor);

        // Explicit reconnect (`again = Some`) fails if the account was missing at start.
        let reconnect_missing_at_start = signin::save(
            &paths,
            UsageProvider::Cursor,
            Some(id.clone()),
            &empty_epochs,
            post_add_membership,
            cursor_signed_in("user-p3-race", "token-bad", "bad@example.com"),
            None,
            None,
        );
        assert!(reconnect_missing_at_start.is_err());

        // Concurrent reconnect from window A updates credentials and bumps epoch atomically.
        signin::save(
            &paths,
            UsageProvider::Cursor,
            Some(id.clone()),
            &reconnect_epochs,
            post_add_membership,
            cursor_signed_in("user-p3-race", "token-v2", "newer@example.com"),
            None,
            None,
        )
        .unwrap();

        // A stale refresh captured at `old_epoch` must not write renewed credentials, stale
        // Grok identity, or stale readings over the new login.
        publish_fenced(
            &paths,
            &old_account,
            old_epoch,
            Ok((
                Reading {
                    usage: Vec::new(),
                    plan: Some("stale-plan".into()),
                    details: Vec::new(),
                },
                Some(store::Credential {
                    access_token: "stale-renewed-token".into(),
                    ..Default::default()
                }),
                Some(("StaleName".into(), "stale@example.com".into())),
            )),
        );

        let saved = store::read(&paths).unwrap();
        let current = saved.iter().find(|a| a.id == id).unwrap();
        assert_eq!(current.credential.access_token, "token-v2");
        assert_eq!(current.email, "newer@example.com");
        assert!(reading(&id).is_none());

        // Window B finishing a concurrent reconnect that started at `old_epoch` is rejected.
        let concurrent_reconnect = signin::save(
            &paths,
            UsageProvider::Cursor,
            Some(id.clone()),
            &reconnect_epochs,
            post_add_membership,
            cursor_signed_in("user-p3-race", "token-window-b", "window-b@example.com"),
            None,
            None,
        );
        assert!(concurrent_reconnect.is_err());

        // Remove the Cursor account (bumping provider membership + account epoch).
        let mut remove_params = Map::new();
        remove_params.insert("operation".into(), json!("remove"));
        remove_params.insert("id".into(), json!(id));
        handle(&paths, &remove_params).unwrap();
        assert!(store::read(&paths).unwrap().is_empty());

        // An in-flight Add started before A's add+remove must NOT recreate the deleted login.
        let stale_add_after_remove = signin::save(
            &paths,
            UsageProvider::Cursor,
            None,
            &empty_epochs,
            start_membership,
            cursor_signed_in("user-p3-race", "token-zombie", "zombie@example.com"),
            None,
            None,
        );
        assert!(stale_add_after_remove.is_err());
        assert!(store::read(&paths).unwrap().is_empty());

        // Explicit reconnect started before removal must NOT recreate the deleted login either.
        let reconnect_after_remove = signin::save(
            &paths,
            UsageProvider::Cursor,
            Some(id.clone()),
            &reconnect_epochs,
            post_add_membership,
            cursor_signed_in("user-p3-race", "token-zombie-reconnect", "zr@example.com"),
            None,
            None,
        );
        assert!(reconnect_after_remove.is_err());
        assert!(store::read(&paths).unwrap().is_empty());

        // A fresh Add started AFTER removal captures the new membership epoch and succeeds cleanly.
        let after_remove_membership = provider_membership_epoch(UsageProvider::Cursor);
        let fresh_id = signin::save(
            &paths,
            UsageProvider::Cursor,
            None,
            &empty_epochs,
            after_remove_membership,
            cursor_signed_in("user-p3-fresh", "token-fresh", "fresh@example.com"),
            None,
            None,
        )
        .unwrap();
        let final_saved = store::read(&paths).unwrap();
        assert_eq!(final_saved.len(), 1);
        assert_eq!(final_saved[0].id, fresh_id);
        assert_eq!(final_saved[0].credential.access_token, "token-fresh");
    }
}
