//! A usage-only sign-in in progress: the job Settings polls, what it shows (the page to open, the
//! code to type, a box for a pasted code), and the provider's sign-in running on its own thread.
//!
//! CDXC:AgentProviders 2026-11-05 WHY:
//! The client opens the page the job names (`url`), not gxserver, so a sign-in started from a
//! window opens there. The job stays until the window acknowledges it or a newer one replaces it.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::http::Failure;
use super::store::{self, Credential, UsageAccount};
use super::UsageProvider;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

/// What a finished sign-in returns: the account it signed in to.
pub(crate) struct SignedIn {
    pub identity: String,
    pub name: String,
    pub email: String,
    pub credential: Credential,
}

struct Job {
    view: Value,
    cancelled: bool,
    input: Option<String>,
}

type Shared = Arc<(Mutex<Job>, Condvar)>;

fn jobs() -> &'static Mutex<HashMap<String, Shared>> {
    static JOBS: std::sync::OnceLock<Mutex<HashMap<String, Shared>>> = std::sync::OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The running sign-in's handle on its job.
pub(crate) struct Progress {
    job: Shared,
}

impl Progress {
    fn change(&self, apply: impl FnOnce(&mut Value)) {
        let (job, _) = &*self.job;
        let mut job = job.lock().unwrap_or_else(|e| e.into_inner());
        apply(&mut job.view);
    }
    /// The page to sign in on; `accepts_code` shows a box for a code the browser may show.
    pub(crate) fn show_url(&self, url: &str, accepts_code: bool) {
        self.change(|view| {
            view["status"] = json!("waiting");
            view["url"] = json!(url);
            view["acceptsCode"] = json!(accepts_code);
        });
    }
    /// A device code to type on the provider's page.
    pub(crate) fn show_code(&self, url: &str, code: &str) {
        self.change(|view| {
            view["status"] = json!("waiting");
            view["url"] = json!(url);
            view["userCode"] = json!(code);
        });
    }
    pub(crate) fn saving(&self) {
        self.change(|view| {
            view["status"] = json!("saving");
            view["note"] = Value::Null;
        });
    }
    /// Waits up to `for_how_long`, waking early for a cancel; `true` once cancelled.
    pub(crate) fn wait(&self, for_how_long: Duration) -> bool {
        let (job, wake) = &*self.job;
        let job = job.lock().unwrap_or_else(|e| e.into_inner());
        if job.cancelled {
            return true;
        }
        let (job, _) = wake
            .wait_timeout(job, for_how_long)
            .unwrap_or_else(|e| e.into_inner());
        job.cancelled
    }
}

/// Starts a sign-in for `provider`; `account_id` signs an account already saved in again.
pub(crate) fn start(
    paths: &GxserverPaths,
    provider: UsageProvider,
    owner: &str,
    account_id: Option<String>,
) -> Result<Value, DomainStateError> {
    let id = uuid::Uuid::new_v4().to_string();
    let view = json!({
        "id": id, "owner": owner, "provider": provider, "status": "starting",
        "accountId": account_id, "createdAt": chrono::Utc::now().timestamp_millis(),
    });
    let job: Shared = Arc::new((
        Mutex::new(Job {
            view: view.clone(),
            cancelled: false,
            input: None,
        }),
        Condvar::new(),
    ));
    {
        let mut all = jobs().lock().unwrap_or_else(|e| e.into_inner());
        // One sign-in per window and provider: a new one replaces the last.
        all.retain(|_, other| {
            let (other, wake) = &**other;
            let mut other = other.lock().unwrap_or_else(|e| e.into_inner());
            let replaced =
                other.view["owner"] == owner && other.view["provider"] == json!(provider);
            if replaced {
                other.cancelled = true;
                wake.notify_all();
            }
            !replaced
        });
        all.insert(id.clone(), job.clone());
    }
    let paths = paths.clone();
    // Snapshot every existing account's epoch AND this provider's add/remove membership epoch
    // under `store::lock()` before sign-in begins so concurrent reconnects (`again = Some`),
    // concurrent Adds (`again = None`), and add+remove races across windows are fenced cleanly.
    let (started_epochs, started_provider_membership): (HashMap<String, u64>, u64) = {
        let _lock = store::lock();
        let epochs = store::read(&paths)
            .unwrap_or_default()
            .into_iter()
            .map(|account| {
                let epoch = crate::accounts::epoch::current(&account.id);
                (account.id, epoch)
            })
            .collect();
        let membership = super::provider_membership_epoch(provider);
        (epochs, membership)
    };
    std::thread::spawn(move || {
        let progress = Progress { job: job.clone() };
        let mut first_reading = None;
        let started = (provider == UsageProvider::Antigravity)
            .then(|| *super::antigravity::login_generation());
        let result = match provider {
            UsageProvider::Cursor => super::cursor::sign_in(&progress),
            UsageProvider::Copilot => super::copilot::sign_in(&progress),
            UsageProvider::Antigravity => {
                super::antigravity::sign_in(&paths, &progress).map(|(account, reading)| {
                    first_reading = Some(reading);
                    account
                })
            }
            UsageProvider::Grok => super::grok::sign_in(&progress).map(|(account, reading)| {
                first_reading = Some(super::fresh_reading(reading));
                account
            }),
            UsageProvider::Gemini => Err(Failure::Unavailable(super::retire::RETIRED.to_string())),
        }
        .and_then(|signed_in| {
            // Serialize cancellation, Antigravity login generation, store write, epoch bump, and
            // reading replacement under one consistent lock order:
            // `job.0 -> antigravity::login_generation -> store::lock -> epoch::table -> readings`.
            let active = job.0.lock().unwrap_or_else(|e| e.into_inner());
            if active.cancelled {
                return Err(Failure::Unavailable("Sign-in cancelled.".into()));
            }
            let mut generation = started.map(|_| super::antigravity::login_generation());
            if generation.as_deref().copied() != started {
                return Err(Failure::Unavailable(
                    "The Antigravity account changed. Try adding it again.".into(),
                ));
            }
            save(
                &paths,
                provider,
                account_id,
                &started_epochs,
                started_provider_membership,
                signed_in,
                first_reading,
                generation.as_deref_mut(),
            )
        });
        if result.is_err() && provider == UsageProvider::Antigravity {
            super::antigravity::forget_folder(&paths);
        }
        progress.change(|view| match result {
            Ok(id) => {
                view["status"] = json!("complete");
                view["accountId"] = json!(id);
                view["url"] = Value::Null;
                view["userCode"] = Value::Null;
            }
            Err(failure) => {
                view["status"] = json!("failed");
                view["error"] = json!(failure.message());
                view["errorDetail"] = json!(failure.said());
            }
        });
    });
    Ok(view)
}

/// Saves a finished sign-in atomically with its epoch bump and reading update under `store::lock()`.
/// A new account starts shown in the sidebar (CDXC:AgentProviders 2026-11-03 on
/// `new_saved_account`); signing an account in again keeps its name and settings, refuses another
/// account, and rejects stale concurrent adds or reconnects from another window.
pub(super) fn save(
    paths: &GxserverPaths,
    provider: UsageProvider,
    again: Option<String>,
    started_epochs: &HashMap<String, u64>,
    started_provider_membership: u64,
    signed_in: SignedIn,
    first_reading: Option<super::Cached>,
    generation: Option<&mut u64>,
) -> Result<String, Failure> {
    let _lock = store::lock();
    let mut accounts = store::read(paths).map_err(|e| Failure::Unavailable(e.to_string()))?;
    let id = super::account_id(provider, &signed_in.identity);
    if let Some(again) = again {
        if again != id {
            return Err(Failure::Unavailable(
                "That's a different account. Sign in to this one, or remove it and add the other."
                    .into(),
            ));
        }
        // Explicit reconnect requires the account to have existed at start, still exist at save,
        // and still sit at the same epoch.
        let Some(&expected) = started_epochs.get(&id) else {
            return Err(Failure::Unavailable(
                "This account was not saved when sign-in started. Add it again.".into(),
            ));
        };
        if !accounts.iter().any(|account| account.id == id)
            || !crate::accounts::epoch::is_current(&id, expected)
        {
            return Err(Failure::Unavailable(
                "This account changed while you were signing in. Try signing in again.".into(),
            ));
        }
    } else {
        // In-flight Add is invalidated if any row for this provider was added or removed while
        // sign-in ran (prevents recreating a deleted login or racing past another Add).
        if super::provider_membership_epoch(provider) != started_provider_membership {
            return Err(Failure::Unavailable(
                "Accounts for this provider changed while you were signing in. Try adding it again."
                    .into(),
            ));
        }
        // Re-enforce one Cursor and one Copilot account per computer under `store::lock()`.
        if matches!(provider, UsageProvider::Cursor | UsageProvider::Copilot)
            && accounts
                .iter()
                .any(|account| account.provider == provider && account.id != id)
        {
            let label = if provider == UsageProvider::Cursor {
                "Cursor"
            } else {
                "Copilot"
            };
            return Err(Failure::Unavailable(format!(
                "{label} is already added on this computer. To use another {label} account, remove this one first."
            )));
        }
        if accounts.iter().any(|account| account.id == id) {
            let current = crate::accounts::epoch::current(&id);
            if started_epochs.get(&id).copied() != Some(current) {
                return Err(Failure::Unavailable(
                    "This account was already added or changed while you were signing in. Try again."
                        .into(),
                ));
            }
        }
    }
    let added = match accounts.iter_mut().find(|account| account.id == id) {
        Some(account) => {
            account.credential = signed_in.credential;
            if provider == UsageProvider::Antigravity {
                let follow_name = super::antigravity::is_auto_name(&account.name, &account.email);
                account.email = signed_in.email;
                if follow_name {
                    account.name = super::antigravity::display_name("", &account.email);
                }
            } else if provider == UsageProvider::Grok {
                super::grok::sync_identity(account, &signed_in.name, &signed_in.email);
            } else if !signed_in.email.is_empty() {
                account.email = signed_in.email;
            }
            false
        }
        None => {
            accounts.push(UsageAccount {
                id: id.clone(),
                provider,
                identity: signed_in.identity,
                name: signed_in.name,
                email: signed_in.email,
                show_in_titlebar: true,
                user_disabled: false,
                credential: signed_in.credential,
            });
            true
        }
    };
    store::write(paths, &accounts).map_err(|e| Failure::Unavailable(e.to_string()))?;
    if added {
        super::bump_provider_membership(provider);
    }
    if let Some(current) = generation {
        *current = current.wrapping_add(1);
    }
    crate::accounts::epoch::bump(&id);
    super::forget_reading(&id);
    if let Some(reading) = first_reading {
        super::keep_reading(&id, reading);
    }
    Ok(id)
}

fn find(id: &str, owner: &str) -> Result<Shared, DomainStateError> {
    let all = jobs().lock().unwrap_or_else(|e| e.into_inner());
    let job = all
        .get(id)
        .cloned()
        .ok_or_else(|| DomainStateError::not_found("Sign-in not found."))?;
    if job.0.lock().unwrap_or_else(|e| e.into_inner()).view["owner"] != owner {
        return Err(DomainStateError::bad_request(
            "This sign-in belongs to another window.",
        ));
    }
    Ok(job)
}

/// `usageSignInStatus`, `usageSignInInput`, `usageSignInCancel` and `usageSignInAcknowledge`.
pub(crate) fn operate(
    operation: &str,
    id: &str,
    owner: &str,
    input: Option<&str>,
) -> Result<Value, DomainStateError> {
    let shared = find(id, owner)?;
    let (job, wake) = &*shared;
    let mut job = job.lock().unwrap_or_else(|e| e.into_inner());
    match operation {
        "usageSignInInput" => {
            job.input = input
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string);
            wake.notify_all();
        }
        "usageSignInCancel" => {
            job.cancelled = true;
            wake.notify_all();
        }
        "usageSignInAcknowledge" => {
            let view = job.view.clone();
            drop(job);
            jobs().lock().unwrap_or_else(|e| e.into_inner()).remove(id);
            return Ok(view);
        }
        _ => {}
    }
    Ok(job.view.clone())
}
