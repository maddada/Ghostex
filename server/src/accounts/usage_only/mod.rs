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
mod grok;
mod http;
mod retire;
mod sealed;
mod signin;
mod store;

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

/// Reads one account's usage, saves renewed tokens and keeps the result.
fn refresh(paths: &GxserverPaths, account: &store::UsageAccount) {
    if !reading_now()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(account.id.clone())
    {
        return;
    }
    match account.provider {
        UsageProvider::Antigravity => antigravity::refresh(paths, account),
        UsageProvider::Cursor => publish(paths, account, cursor::read(account)),
        UsageProvider::Copilot => publish(paths, account, copilot::read(account)),
        UsageProvider::Grok => publish(paths, account, grok::read(paths, account)),
        UsageProvider::Gemini => publish(
            paths,
            account,
            Err(http::Failure::Unavailable(retire::RETIRED.to_string())),
        ),
    }
    reading_now()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&account.id);
}

fn publish(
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
                let _ = store::update(paths, &account.id, |saved| saved.credential = credential);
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

/// The rows for `usageAccounts`. `sidebar_only` keeps the accounts shown in the sidebar.
pub(crate) fn rows(
    paths: &GxserverPaths,
    sidebar_only: bool,
    wait: Wait,
    user_asked: bool,
) -> Vec<Value> {
    let accounts = {
        let _lock = store::lock();
        store::read(paths).unwrap_or_default()
    };
    let accounts: Vec<_> = accounts
        .into_iter()
        .filter(|account| !retire::is_retired(account.provider))
        .filter(|account| {
            account.provider != UsageProvider::Antigravity || antigravity::supported_here()
        })
        .collect();
    let active: Vec<_> = accounts
        .iter()
        .filter(|account| !account.user_disabled && (!sidebar_only || account.show_in_titlebar))
        .cloned()
        .collect();
    let mut now = Vec::new();
    let mut later = Vec::new();
    for account in active {
        match reading(&account.id) {
            None if wait != Wait::Never => now.push(account),
            Some(cached)
                if wait == Wait::Always
                    && may_read_again(account.provider, &cached, user_asked) =>
            {
                now.push(account)
            }
            Some(cached)
                if cached.fetched_at.elapsed() < fresh_for(account.provider)
                    && !(reset_passed(&cached)
                        && (account.provider != UsageProvider::Antigravity
                            || cached.fetched_at.elapsed() >= antigravity::AT_MOST_EVERY)) => {}
            _ => later.push(account),
        }
    }
    if !now.is_empty() {
        let threads: Vec<_> = now
            .into_iter()
            .map(|account| {
                let paths = paths.clone();
                std::thread::spawn(move || refresh(&paths, &account))
            })
            .collect();
        for thread in threads {
            let _ = thread.join();
        }
    }
    for account in later {
        let paths = paths.clone();
        std::thread::spawn(move || refresh(&paths, &account));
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
                "status": if account.user_disabled { "disabled" } else { cached.as_ref().map_or("loading", |c| c.status) },
                "usage": cached.as_ref().map(|c| c.usage.clone()).unwrap_or_default(),
                "plan": cached.as_ref().and_then(|c| c.plan.clone()),
                "details": cached.as_ref().map(|c| c.details.clone()).unwrap_or_default(),
                "usageError": cached.as_ref().and_then(|c| c.error.clone()),
                "usageErrorDetail": cached.as_ref().and_then(|c| c.error_detail.clone()),
                "usageUpdatedAt": cached.as_ref().and_then(|c| c.updated_at.clone()),
                "usageStale": cached.as_ref().is_some_and(|c| c.status != "ready" && !c.usage.is_empty()),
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
            let saved = store::update(paths, id, |account| account.user_disabled = !enabled)
                .map_err(io_error)?;
            if saved {
                if let Some(current) = generation.as_mut() {
                    **current = current.wrapping_add(1);
                }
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
            let account = {
                let _lock = store::lock();
                store::read(paths)
                    .map_err(io_error)?
                    .into_iter()
                    .find(|account| account.id == id)
            };
            let Some(account) = account else {
                return Err(DomainStateError::not_found("Account not found."));
            };
            let user_asked = params.get(USER_ASKED).and_then(Value::as_bool) == Some(true);
            let again = reading(&account.id)
                .is_none_or(|cached| may_read_again(account.provider, &cached, user_asked));
            if again && !account.user_disabled && !retire::is_retired(account.provider) {
                refresh(paths, &account);
            }
            let message = reading(&account.id).and_then(|cached| cached.error);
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
                let before = accounts.len();
                let antigravity = accounts.iter().any(|account| {
                    account.id == id && account.provider == UsageProvider::Antigravity
                });
                accounts.retain(|account| account.id != id);
                store::write(paths, &accounts).map_err(io_error)?;
                (accounts.len() != before, antigravity)
            };
            if antigravity {
                *generation = generation.wrapping_add(1);
            }
            forget_reading(id);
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
