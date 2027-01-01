//! Agent logins for boxes (`agentLogins`, `setAgentLogin`): which saved Claude and Codex accounts a
//! box may run on, and each Claude account's box token.
//!
//! CDXC:CloudBoxes 2026-11-02 DECISION: the user chose a box token for Claude (D5 "box token"): Allow on cloud boxes runs `claude setup-token` once per account (one browser approval), and boxes get that one-year token as `CLAUDE_CODE_OAUTH_TOKEN`. It never rotates, so the computer's own login is never signed out; claude.ai connectors and Remote Control don't work on a box. Codex accounts are allowed as they are (D6 "copy and send back": `auth.json` refreshed on the computer, copied at boot, refreshed copies written back), so no sign-in runs for them here.
//!
//! The tokens are sealed with the vault (`server/src/vault.rs`) in `auth/cloud-box-logins.json`;
//! nothing here logs them, and they leave this file only through [`injected_claude_accounts`] and,
//! for the user's other computers, `long_token.rs` (`token_to_send`).
//!
//! CDXC:CloudBoxes 2026-12-27 DECISION: user picked a token for computers without a screen (Q2916)
//! on the page that said "In an account's Manage page you make one token and tick which computers
//! may use it. Boxes use the same one", with "everyone off by default" (Q2918). So an account has
//! one token, whichever page made it: allowing boxes takes the token the account already has, a
//! token made for computers doesn't allow boxes, and removing the account from boxes keeps a token
//! that computers use.
//! SEE-ALSO: packages/gx-protocol/src/cloud_box/logins.rs, apps/desktop/src/app/window/settings_modal/tabs/cloud_boxes/logins.rs.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use ghostex_gx_protocol::cloud_box::{
    AgentLoginsResult, BoxInjectedAccount, CloudAgentLogin, CloudAgentLoginState,
};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use serde::{Deserialize, Serialize};

use super::long_token::LongToken;
use super::params::internal;
use crate::accounts::model::Provider;
use crate::accounts::setup_terminal::{LoginTerminal, COLS, ROWS};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::platform::kept_file::read_json_to_change;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

const STORE_FILE: &str = "cloud-box-logins.json";
/// How long `claude setup-token` may wait for the browser approval.
const SETUP_TOKEN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// `sk-ant-oat01-…`, and `oat02-` since Claude Code 2.1.332.
pub(super) const CLAUDE_TOKEN_PREFIX: &str = "sk-ant-oat";
/// `claude setup-token` makes a token that works for one year.
const CLAUDE_TOKEN_DAYS: i64 = 365;
/// How much of `claude setup-token`'s raw output is kept to find the page's link in.
const RAW_OUTPUT_LIMIT: usize = 256 * 1024;
const CLAUDE_READY_DETAIL: &str =
    "Boxes use a one-year box token, so this computer stays signed in. claude.ai connectors and Remote Control don't work on a box.";
const TOKEN_ENDED_DETAIL: &str =
    "The one-year box token ended, so boxes no longer use this account. Try again to make a new one.";
const CODEX_READY_DETAIL: &str =
    "Boxes get a fresh copy of this login at boot and send refreshed sign-ins back to this computer.";
/// A Codex account's row while Don't allow is chosen on Settings › Accounts.
const CODEX_NOT_ALLOWED_DETAIL: &str = "Off: Ghostex isn't allowed to read your Codex sign-in, so Codex on a box asks you to sign in there. Allow it in Settings › Accounts.";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StoredLogin {
    pub(super) agent: String,
    /// When the login was allowed; for Claude, when its token was made, which is what its end day
    /// is counted from.
    pub(super) allowed_at: String,
    /// Claude only: the sealed box token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sealed_token: Option<String>,
    /// As [`Token::made_on`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    made_on: Option<String>,
}

/// CDXC:CloudBoxes 2026-12-27 WHY:
/// An older Ghostex offers every login in `logins` on boxes, so a token made for computers never
/// goes there unless the user allowed boxes too: it lives in `long_tokens`, which an older Ghostex
/// skips. Its next save of this file leaves `long_tokens` out, so after going back and forward a
/// token that only computers used has to be made again.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Store {
    /// The accounts allowed on boxes.
    #[serde(default)]
    pub(super) logins: BTreeMap<String, StoredLogin>,
    /// The Claude tokens made for the user's other computers (long_token.rs).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) long_tokens: BTreeMap<String, LongToken>,
}

/// A Claude account's token.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Token {
    /// When Ghostex got it, which also tells it apart from the account's token before it.
    pub(super) made_at: String,
    /// Only for a token the user pasted (pasted_token.rs): the day it was made as they gave it, or
    /// "" when they didn't know. It then has no end day; never invent one.
    pub(super) made_on: Option<String>,
    pub(super) sealed: String,
    /// It is known to be this account's: Claude named its organization, or the user said so.
    pub(super) sure: bool,
}

impl Token {
    pub(super) fn ends_at(&self) -> Option<DateTime<Utc>> {
        made(self.made_on.as_deref().unwrap_or(&self.made_at)).map(ends_after)
    }

    pub(super) fn ended(&self) -> bool {
        self.ends_at().is_some_and(|at| at <= Utc::now())
    }
}

/// The day a token made at `made` ends.
pub(super) fn ends_after(made: DateTime<Utc>) -> DateTime<Utc> {
    made + chrono::Duration::days(CLAUDE_TOKEN_DAYS)
}

/// The day a token was made that ends at `ends`.
pub(super) fn began(ends: DateTime<Utc>) -> DateTime<Utc> {
    ends - chrono::Duration::days(CLAUDE_TOKEN_DAYS)
}

pub(super) fn made(at: &str) -> Option<DateTime<Utc>> {
    Some(DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Utc))
}

impl StoredLogin {
    fn token(&self) -> Option<Token> {
        Some(Token {
            made_at: self.allowed_at.clone(),
            made_on: self.made_on.clone(),
            sealed: self.sealed_token.clone()?,
            sure: false,
        })
    }
}

impl Store {
    /// The account's one token. One made for boxes only was never compared with the account, so it
    /// counts only while the computers have none that works.
    pub(super) fn token(&self, account_id: &str) -> Option<Token> {
        let boxes = self.logins.get(account_id).and_then(StoredLogin::token);
        let computers = self.long_tokens.get(account_id).and_then(|long| {
            Some(Token {
                made_at: long.made_at.clone(),
                made_on: long.made_on.clone(),
                sealed: long.sealed_token.clone()?,
                sure: long.sure,
            })
        });
        match (boxes, computers) {
            (Some(boxes), Some(computers))
                if computers.ended() && made(&boxes.made_at) > made(&computers.made_at) =>
            {
                Some(boxes)
            }
            (boxes, computers) => computers.or(boxes),
        }
    }

    /// Saves `token` for boxes, for computers, and wherever the account's token is already used.
    pub(super) fn put_token(&mut self, account_id: &str, token: &Token, uses: Uses) {
        if uses.boxes || self.logins.contains_key(account_id) {
            self.logins.insert(
                account_id.to_string(),
                StoredLogin {
                    agent: "claude".to_string(),
                    allowed_at: token.made_at.clone(),
                    sealed_token: Some(token.sealed.clone()),
                    made_on: token.made_on.clone(),
                },
            );
        }
        if uses.computers || (token.sure && self.long_tokens.contains_key(account_id)) {
            let long = self.long_tokens.entry(account_id.to_string()).or_default();
            // `keep_sent` names the sender again for one that another computer made.
            if long.made_at != token.made_at {
                long.from = None;
            }
            long.made_at = token.made_at.clone();
            long.made_on = token.made_on.clone();
            long.sealed_token = Some(token.sealed.clone());
            long.sure = token.sure;
        }
    }
}

/// What a token is made for: the page (or both pages) that asked for it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Uses {
    pub(super) boxes: bool,
    pub(super) computers: bool,
}

impl Uses {
    pub(super) const BOXES: Self = Self {
        boxes: true,
        computers: false,
    };
    pub(super) const COMPUTERS: Self = Self {
        boxes: false,
        computers: true,
    };

    pub(super) fn with(self, other: Self) -> Self {
        Self {
            boxes: self.boxes || other.boxes,
            computers: self.computers || other.computers,
        }
    }

    fn without(self, other: Self) -> Self {
        Self {
            boxes: self.boxes && !other.boxes,
            computers: self.computers && !other.computers,
        }
    }

    fn any(self) -> bool {
        self.boxes || self.computers
    }

    fn covers(self, other: Self) -> bool {
        self.with(other) == self
    }
}

/// A `claude setup-token` run in progress, or the failure of the last one.
#[derive(Clone)]
pub(super) enum Run {
    Waiting {
        uses: Uses,
        auth_url: Option<String>,
        /// Set by Cancel; the run's thread stops the process when it sees it. Also tells this run
        /// apart from a newer one for the same account.
        cancel: Arc<AtomicBool>,
    },
    /// Approved: Claude is asked whether the token works and whose it is.
    Checking {
        uses: Uses,
        cancel: Arc<AtomicBool>,
    },
    /// The token works but isn't known to be this account's. It is kept here, sealed, until the
    /// user says whose it is, and is gone when they don't.
    Asks {
        uses: Uses,
        asks: Asks,
        token: Token,
    },
    Failed(String, Uses),
}

impl Run {
    fn uses(&self) -> Uses {
        match self {
            Run::Waiting { uses, .. }
            | Run::Checking { uses, .. }
            | Run::Asks { uses, .. }
            | Run::Failed(_, uses) => *uses,
        }
    }

    fn uses_mut(&mut self) -> &mut Uses {
        match self {
            Run::Waiting { uses, .. }
            | Run::Checking { uses, .. }
            | Run::Asks { uses, .. }
            | Run::Failed(_, uses) => uses,
        }
    }

    /// What stops it, while it works.
    fn works(&self) -> Option<&Arc<AtomicBool>> {
        match self {
            Run::Waiting { cancel, .. } | Run::Checking { cancel, .. } => Some(cancel),
            Run::Asks { .. } | Run::Failed(..) => None,
        }
    }
}

/// Why a token that works wasn't saved.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asks {
    /// The browser approved another account: its id, when it is one of the user's here.
    Another(Option<String>),
    /// Claude didn't say which account it was, or two accounts here share what it says.
    Unsure,
}

impl Asks {
    /// For the pages that only show a failure.
    pub(crate) fn sentence(&self) -> String {
        match self {
            Asks::Another(_) => "Claude's page was signed in to another account, so nothing was saved. Switch accounts there, then try again.",
            Asks::Unsure => "Ghostex couldn't tell which account you approved, so nothing was saved. Try again.",
        }
        .to_string()
    }
}

/// How a run ended when it didn't save its token.
enum Unsaved {
    Asks(Asks, Token),
    Failed(String),
}

impl From<String> for Unsaved {
    fn from(message: String) -> Self {
        Unsaved::Failed(message)
    }
}

/// What [`run_setup_token`] answers when Cancel stopped it.
const CANCELLED: &str = "Cancelled.";

fn runs() -> &'static Mutex<HashMap<String, Run>> {
    static RUNS: OnceLock<Mutex<HashMap<String, Run>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn set_run(account_id: &str, run: Option<Run>) {
    let mut map = runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match run {
        Some(run) => map.insert(account_id.to_string(), run),
        None => map.remove(account_id),
    };
}

/// The account's run, where it was asked for by `uses`.
pub(super) fn run_for(account_id: &str, uses: Uses) -> Option<Run> {
    let map = runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.get(account_id)
        .filter(|run| run.uses().covers(uses))
        .cloned()
}

/// Cancel on the page `uses`: a run the other page asked for too goes on for that one. True when
/// this page was waiting.
pub(super) fn cancel_run_for(account_id: &str, uses: Uses) -> bool {
    let waiting = {
        let mut map = runs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match map.get_mut(account_id) {
            Some(run) if run.works().is_some() => {
                if !run.uses().covers(uses) {
                    return false;
                }
                let left = run.uses().without(uses);
                if left.any() {
                    *run.uses_mut() = left;
                    return true;
                }
                true
            }
            Some(_) => false,
            None => return false,
        }
    };
    cancel_run(account_id);
    waiting
}

/// Cancel: stops the account's waiting `claude setup-token` run (its thread kills the process
/// within a poll) and forgets it, so the row goes back to how it was before Allow. True when a run
/// was waiting.
fn cancel_run(account_id: &str) -> bool {
    let mut map = runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let waiting = match map.get(account_id).and_then(Run::works) {
        Some(cancel) => {
            cancel.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    };
    map.remove(account_id);
    waiting
}

/// Stops the account's run and answers who asked for it: a pasted token took its place.
pub(super) fn drop_run(account_id: &str) -> Option<Uses> {
    let asked = run_for(account_id, Uses::default())
        .filter(|run| run.works().is_some())
        .map(|run| run.uses());
    cancel_run(account_id);
    asked
}

/// The browser's part is over: what was approved is being checked now.
fn note_checking(account_id: &str, own: &Arc<AtomicBool>) {
    let mut map = runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(run) = map.get_mut(account_id) {
        if run.works().is_some_and(|cancel| Arc::ptr_eq(cancel, own)) {
            *run = Run::Checking {
                uses: run.uses(),
                cancel: own.clone(),
            };
        }
    }
}

/// Saves the token that `asked_for`'s run could not place as `account_id`'s. An error is a
/// sentence for the user.
pub(super) fn accept(
    paths: &GxserverPaths,
    asked_for: &str,
    account_id: &str,
) -> Result<(), String> {
    let Some(Run::Asks {
        uses,
        asks,
        mut token,
    }) = run_for(asked_for, Uses::default())
    else {
        return Err("That approval is no longer open. Try again.".to_string());
    };
    let allowed = match asks {
        Asks::Another(Some(whose)) => whose == account_id,
        Asks::Another(None) => false,
        Asks::Unsure => asked_for == account_id,
    };
    if !allowed {
        return Err("That approval belongs to another account. Try again.".to_string());
    }
    token.sure = true;
    update_store(paths, |store| store.put_token(account_id, &token, uses))?;
    cancel_run(asked_for);
    Ok(())
}

/// The end of the run that `cancel` belongs to: a failure is kept for the row, unless the run was
/// cancelled or a newer run has taken its place.
fn settle_run(account_id: &str, cancel: &Arc<AtomicBool>, outcome: Result<(), Unsaved>) {
    let mut map = runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let uses = match map.get(account_id) {
        Some(run) if run.works().is_some_and(|own| Arc::ptr_eq(own, cancel)) => run.uses(),
        _ => return,
    };
    let left = match outcome {
        Err(_) if cancel.load(Ordering::SeqCst) => None,
        Err(Unsaved::Failed(message)) => Some(Run::Failed(message, uses)),
        Err(Unsaved::Asks(asks, token)) => Some(Run::Asks { uses, asks, token }),
        Ok(()) => None,
    };
    match left {
        Some(run) => map.insert(account_id.to_string(), run),
        None => map.remove(account_id),
    };
}

fn store_path(paths: &GxserverPaths) -> PathBuf {
    paths.auth_dir.join(STORE_FILE)
}

/// One writer at a time: the file is read, changed and written back whole.
fn store_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub(super) fn read_store(paths: &GxserverPaths) -> Store {
    std::fs::read(store_path(paths))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_store(paths: &GxserverPaths, store: &Store) -> Result<(), String> {
    let path = store_path(paths);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(store).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        crate::platform::owner_only::restrict_file(&temporary);
        file.write_all(&bytes).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
    }
    std::fs::rename(&temporary, &path).map_err(|error| error.to_string())
}

pub(super) fn update_store(
    paths: &GxserverPaths,
    change: impl FnOnce(&mut Store),
) -> Result<(), String> {
    let _guard = store_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut store: Store = read_json_to_change(&store_path(paths))?;
    change(&mut store);
    write_store(paths, &store).map_err(|error| {
        eprintln!("Could not save the box sign-ins: {error}");
        "Couldn't save the sign-in. Check that your disk isn't full, then try again.".to_string()
    })?;
    super::long_token::remember(&store);
    Ok(())
}

/// The saved Claude and Codex accounts the user has not turned off: (id, agent, name).
fn accounts(state: &AppState) -> Result<Vec<(String, Provider, String)>, DomainStateError> {
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| internal(format!("SQLite gxserver state error: {error}")))?;
    let registry = crate::accounts::store::read(&db)?;
    Ok(registry
        .accounts
        .into_iter()
        .filter(|account| !account.user_disabled && account.provider != Provider::Grok)
        .map(|account| (account.id, account.provider, account.name))
        .collect())
}

/// `agentLogins`. Blocking.
pub(super) fn list(state: &AppState) -> Result<AgentLoginsResult, DomainStateError> {
    let store = read_store(&state.paths);
    let sign_ins_allowed = crate::agent_data_access::sign_ins_allowed();
    let logins = accounts(state)?
        .into_iter()
        .map(|(account_id, provider, name)| {
            let saved = store.logins.get(&account_id);
            let mut row = CloudAgentLogin {
                agent: provider.id().to_string(),
                name,
                state: CloudAgentLoginState::NotAllowed,
                auth_url: None,
                detail: None,
                allowed_at: saved.map(|saved| saved.allowed_at.clone()),
                ends_at: saved.and_then(token_end).map(|at| at.to_rfc3339()),
                account_id: account_id.clone(),
            };
            match (run_for(&account_id, Uses::BOXES), saved) {
                (Some(Run::Waiting { auth_url, .. }), _) => {
                    row.state = CloudAgentLoginState::Waiting;
                    row.auth_url = auth_url;
                }
                (Some(Run::Checking { .. }), _) => row.state = CloudAgentLoginState::Waiting,
                (None, Some(saved)) if token_ended(saved) => {
                    row.state = CloudAgentLoginState::Error;
                    row.detail = Some(TOKEN_ENDED_DETAIL.to_string());
                }
                (_, Some(saved))
                    if provider == Provider::Codex
                        || (saved.sealed_token.is_some() && !token_ended(saved)) =>
                {
                    row.state = CloudAgentLoginState::Ready;
                    row.detail = Some(
                        match provider {
                            Provider::Claude => CLAUDE_READY_DETAIL,
                            // `accounts` lists no Grok account.
                            Provider::Codex | Provider::Grok => CODEX_READY_DETAIL,
                        }
                        .to_string(),
                    );
                }
                // A failed try says why, also while an ended token is still saved.
                (Some(Run::Failed(message, _)), _) => {
                    row.state = CloudAgentLoginState::Error;
                    row.detail = Some(message);
                }
                (Some(Run::Asks { asks, .. }), _) => {
                    row.state = CloudAgentLoginState::Error;
                    row.detail = Some(asks.sentence());
                }
                _ => {}
            }
            if provider == Provider::Codex && !sign_ins_allowed {
                row.state = CloudAgentLoginState::Error;
                row.detail = Some(CODEX_NOT_ALLOWED_DETAIL.to_string());
            }
            row
        })
        .collect();
    Ok(AgentLoginsResult { logins })
}

/// `setAgentLogin`. Blocking; a Claude allow returns at once with the account `waiting` and the
/// token arrives (or the failure) on a background thread, then `cloudBoxesChanged` with scope
/// `agentLogins`.
pub(super) fn set(
    state: Arc<AppState>,
    account_id: &str,
    allowed: bool,
) -> Result<AgentLoginsResult, DomainStateError> {
    let (_, provider, _) = accounts(&state)?
        .into_iter()
        .find(|(id, ..)| id == account_id)
        .ok_or_else(|| {
            DomainStateError::not_found(format!(
                "No Claude or Codex account {account_id} in Settings › Accounts."
            ))
        })?;
    if !allowed {
        // Cancel while the approval waits: stop `claude setup-token` and leave the saved login as
        // it was. Remove (nothing waiting) forgets the account's box login.
        if cancel_run_for(account_id, Uses::BOXES) {
            return list(&state);
        }
        update_store(&state.paths, |store| {
            store.logins.remove(account_id);
        })
        .map_err(internal)?;
        return list(&state);
    }
    match provider {
        Provider::Grok => {
            return Err(DomainStateError::bad_request(
                "Boxes can't use Grok accounts.",
            ))
        }
        Provider::Codex if !crate::agent_data_access::sign_ins_allowed() => {
            return Err(DomainStateError {
                code: "forbidden",
                message: CODEX_NOT_ALLOWED_DETAIL.to_string(),
            });
        }
        Provider::Codex => {
            update_store(&state.paths, |store| {
                store.logins.insert(
                    account_id.to_string(),
                    StoredLogin {
                        agent: "codex".to_string(),
                        allowed_at: crate::domain::params::now_iso(),
                        sealed_token: None,
                        made_on: None,
                    },
                );
            })
            .map_err(internal)?;
        }
        Provider::Claude => {
            let store = read_store(&state.paths);
            // The account's token is already made, for its computers: boxes use the same one.
            let usable = store
                .token(account_id)
                .filter(|token| !token.ended())
                .filter(|_| !store.logins.contains_key(account_id));
            match usable {
                Some(token) => update_store(&state.paths, |store| {
                    store.put_token(account_id, &token, Uses::BOXES);
                })
                .map_err(internal)?,
                None => make_token(&state, account_id, Uses::BOXES)?,
            }
        }
    }
    list(&state)
}

/// Starts `claude setup-token` for the account, or joins the run that already waits for it. The
/// token goes wherever the account's token is used, and to `uses`.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// It runs in an empty config folder of its own, not on the account: Claude writes the account the
/// browser approved into the folder it runs in, so a wrong approval renamed the account's own
/// profile (tried with Claude Code 2.1.358). It also works for an account that is signed out here.
pub(super) fn make_token(
    state: &Arc<AppState>,
    account_id: &str,
    uses: Uses,
) -> Result<(), DomainStateError> {
    if let Some(run) = runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(account_id)
        .filter(|run| run.works().is_some())
    {
        *run.uses_mut() = run.uses().with(uses);
        return Ok(());
    }
    let people = Person::all(state)?;
    let person = people
        .iter()
        .find(|person| person.id == account_id)
        .ok_or_else(|| DomainStateError::not_found("Claude account not found."))?
        .clone();
    let claude = crate::accounts::helpers::probe_executable(&state.paths.home_dir, "claude")
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "Claude Code isn't installed on this computer. Install it, then try again.",
            )
        })?;
    let cancel = Arc::new(AtomicBool::new(false));
    set_run(
        account_id,
        Some(Run::Waiting {
            uses,
            auth_url: None,
            cancel: cancel.clone(),
        }),
    );
    let account_id = account_id.to_string();
    let state = state.clone();
    std::thread::spawn(move || {
        let argv = [claude.to_string_lossy().into_owned()];
        let outcome = run_setup_token(&argv, &account_id, &person.email, &cancel)
            .map_err(Unsaved::from)
            .and_then(|value| {
                note_checking(&account_id, &cancel);
                super::events::broadcast_scope(&state, &["agentLogins"]);
                place(&state, &person, &people, &value, &cancel)
            });
        settle_run(&account_id, &cancel, outcome);
        if !cancel.load(Ordering::SeqCst) {
            crate::accounts::long_token::settled(&state, &account_id);
        }
        super::events::broadcast_scope(&state, &["agentLogins"]);
    });
    Ok(())
}

/// A saved Claude account, as far as telling whose a token is needs it.
#[derive(Clone, Debug)]
struct Person {
    id: String,
    email: String,
    organization: String,
}

impl Person {
    fn all(state: &AppState) -> Result<Vec<Self>, DomainStateError> {
        let db = open_gxserver_database(&state.paths)
            .map_err(|error| internal(format!("SQLite gxserver state error: {error}")))?;
        Ok(crate::accounts::store::read(&db)?
            .accounts
            .into_iter()
            .filter(|account| account.provider == Provider::Claude)
            .map(|account| {
                let (email, organization) = account.identity.split_once(':').unwrap_or_default();
                Self {
                    email: email.to_string(),
                    organization: organization.to_string(),
                    id: account.id.clone(),
                }
            })
            .collect())
    }
}

/// Whose a token is, by the organization Claude `says` it answers for: `None` when it is `person`'s.
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// A one-year token names no account anywhere, but every answer to it carries the organization it
/// belongs to, and a saved account is an email in an organization. Two people of one team share
/// theirs, so there only the user knows which one the browser was signed in to.
fn asks(person: &Person, people: &[Person], says: Option<&str>) -> Option<Asks> {
    let Some(says) = says.filter(|_| !person.organization.is_empty()) else {
        return Some(Asks::Unsure);
    };
    let mut there = people.iter().filter(|other| other.organization == says);
    match (there.next(), there.next()) {
        (Some(_), Some(_)) if person.organization == says => Some(Asks::Unsure),
        _ if person.organization == says => None,
        (Some(other), None) => Some(Asks::Another(Some(other.id.clone()))),
        _ => Some(Asks::Another(None)),
    }
}

/// Tries a new token and saves it when it is the account's.
fn place(
    state: &AppState,
    person: &Person,
    people: &[Person],
    value: &str,
    cancel: &AtomicBool,
) -> Result<(), Unsaved> {
    let checked = super::pasted_token::check_made(&state.paths.home_dir, value, cancel)?;
    // Cancel came meanwhile: don't keep it.
    if cancel.load(Ordering::SeqCst) {
        return Err(CANCELLED.to_string().into());
    }
    let asks = asks(person, people, checked.organization.as_deref());
    let token = Token {
        made_at: crate::domain::params::now_iso(),
        made_on: None,
        sealed: crate::vault::seal(&state.paths, value)?,
        sure: asks.is_none(),
    };
    // The other page may have joined, or left, while the approval waited.
    let uses = run_for(&person.id, Uses::default()).map_or(Uses::default(), |run| run.uses());
    // Cloud Boxes has no way to ask, and never knew.
    if let Some(asks) = asks.filter(|asks| uses.computers || *asks != Asks::Unsure) {
        return Err(Unsaved::Asks(asks, token));
    }
    let mut cancelled = false;
    update_store(&state.paths, |store| {
        cancelled = cancel.load(Ordering::SeqCst);
        if !cancelled {
            store.put_token(&person.id, &token, uses);
        }
    })?;
    if cancelled {
        return Err(CANCELLED.to_string().into());
    }
    super::pasted_token::note_limits(&person.id, &checked);
    Ok(())
}

/// Where `claude setup-token` hands its approval page: `$BROWSER` is a two-line script that writes
/// the address to a file here (0700, removed when the run ends), so Ghostex opens the page itself.
/// Claude's own opener went nowhere from gxserver (a browser picker as the default browser, or no
/// window session), and the page it prints instead is hard-wrapped at the terminal's width and
/// asks for a code to be pasted into a terminal nobody sees.
struct BrowserHandoff {
    dir: PathBuf,
}

impl BrowserHandoff {
    fn new() -> Option<Self> {
        if !cfg!(unix) {
            return None;
        }
        let mut entropy = [0u8; 8];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut entropy);
        let suffix: String = entropy.iter().map(|byte| format!("{byte:02x}")).collect();
        let dir = std::env::temp_dir().join(format!("ghostex-box-token-{suffix}"));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).ok()?;
        let handoff = Self { dir };
        let script = handoff.script();
        std::fs::write(&script, browser_script(&handoff.url_file())).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).ok()?;
        }
        Some(handoff)
    }

    fn script(&self) -> PathBuf {
        self.dir.join("browser")
    }

    fn url_file(&self) -> PathBuf {
        self.dir.join("url")
    }

    /// The page Claude asked to open, once it has.
    fn url(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.url_file()).ok()?;
        let url = text.lines().next()?.trim();
        url.starts_with("https://").then(|| url.to_string())
    }
}

impl Drop for BrowserHandoff {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The `$BROWSER` script: saves the address it is given, opens nothing.
fn browser_script(url_file: &std::path::Path) -> String {
    let quoted = url_file.to_string_lossy().replace('\'', "'\\''");
    format!("#!/bin/sh\nprintf '%s\\n' \"$1\" > '{quoted}'\n")
}

/// `page` with the account's email filled in, as `claude auth login --email` does it, so that a
/// browser signed in to another account offers the right one.
fn page_for(page: String, email: &str) -> String {
    let fits = page.contains("/oauth/authorize?") && !page.contains("login_hint=");
    if !fits || !email.contains('@') {
        return page;
    }
    let email = percent_encoding::utf8_percent_encode(email, percent_encoding::NON_ALPHANUMERIC);
    format!("{page}&login_hint={email}")
}

/// Runs `claude setup-token` in a terminal Ghostex reads, until it prints the
/// token. The approval page Claude opens comes to Ghostex through `$BROWSER` ([`BrowserHandoff`])
/// and Ghostex opens it in this computer's browser; its address is kept for Settings' Open the
/// Page Again. Cancel (`cancel` set) stops it within a poll and answers [`CANCELLED`].
fn run_setup_token(
    argv: &[String],
    account_id: &str,
    email: &str,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let (program, arguments) = argv
        .split_first()
        .ok_or_else(|| "Couldn't find Claude for this account.".to_string())?;
    let mut command = CommandBuilder::new(program);
    command.args(arguments);
    command.arg("setup-token");
    let config = tempfile::Builder::new()
        .prefix("ghostex-one-year-")
        .tempdir()
        .map_err(|error| format!("Couldn't prepare a folder for Claude: {error}"))?;
    command.cwd(config.path());
    for name in super::pasted_token::OTHER_LOGINS {
        command.env_remove(name);
    }
    command.env("CLAUDE_CONFIG_DIR", config.path());
    command.env("DISABLE_AUTOUPDATER", "1");
    let handoff = BrowserHandoff::new();
    if let Some(handoff) = &handoff {
        command.env("BROWSER", handoff.script());
    }
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: ROWS,
            cols: COLS,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("Couldn't open a terminal for Claude: {error}"))?;
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("Couldn't read Claude's terminal: {error}"))?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|error| format!("Couldn't write to Claude's terminal: {error}"))?;
    let mut child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("Couldn't run Claude ({error}). Is Claude Code installed?"))?;
    drop(pair.slave);
    let (sender, output) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        while let Ok(read) = reader.read(&mut buffer) {
            if read == 0 || sender.send(buffer[..read].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut terminal = LoginTerminal::new();
    // The raw output, for the page's whole address in its OSC 8 link (the screen wraps it).
    let mut raw: Vec<u8> = Vec::new();
    let mut opened = false;
    let started = Instant::now();
    let outcome = loop {
        while let Ok(chunk) = output.try_recv() {
            let replies = terminal.process(&chunk);
            if !replies.is_empty() {
                let _ = writer.write_all(&replies);
                let _ = writer.flush();
            }
            if raw.len() < RAW_OUTPUT_LIMIT {
                raw.extend_from_slice(&chunk);
            }
        }
        let screen = terminal.text();
        if let Some(token) = box_token(&screen) {
            break Ok(token);
        }
        let handed = handoff
            .as_ref()
            .and_then(BrowserHandoff::url)
            .map(|page| page_for(page, email));
        if let Some(url) = handed.clone().or_else(|| approval_url(&raw)) {
            let mut map = runs()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(Run::Waiting { auth_url, .. }) = map.get_mut(account_id) {
                // The handed-over page finishes by itself; the printed one is only a fallback.
                if auth_url.is_none() || handed.is_some() {
                    *auth_url = Some(url);
                }
            }
        }
        if let Some(url) = handed.filter(|_| !opened) {
            opened = true;
            super::connect::open_browser(&url);
        }
        if let Ok(Some(status)) = child.try_wait() {
            // Output may still be in the channel when the process ends.
            std::thread::sleep(Duration::from_millis(200));
            while let Ok(chunk) = output.try_recv() {
                terminal.process(&chunk);
            }
            let screen = terminal.text();
            break box_token(&screen).ok_or_else(|| {
                format!(
                    "Claude didn't make a token (exit {}): {}",
                    status.exit_code(),
                    last_line(&screen)
                )
            });
        }
        if cancel.load(Ordering::SeqCst) {
            break Err(CANCELLED.to_string());
        }
        if started.elapsed() >= SETUP_TOKEN_TIMEOUT {
            break Err("The browser approval wasn't finished within 10 minutes.".to_string());
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let _ = child.kill();
    let _ = child.wait();
    outcome
}

/// The `sk-ant-oat…` token `claude setup-token` prints when the approval is done.
fn box_token(screen: &str) -> Option<String> {
    let start = screen.find(CLAUDE_TOKEN_PREFIX)?;
    let token: String = screen[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .collect();
    (token.len() > CLAUDE_TOKEN_PREFIX.len() + 20).then_some(token)
}

/// The approval page Claude prints, whole: from its OSC 8 link (`ESC ] 8 ; params ; URL BEL`),
/// since the text under it is hard-wrapped at the terminal's width.
fn approval_url(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    text.split("\u{1b}]8;").skip(1).find_map(|link| {
        let (_, rest) = link.split_once(';')?;
        let end = rest.find(['\u{7}', '\u{1b}'])?;
        let url = &rest[..end];
        (url.starts_with("https://") && url.contains("oauth")).then(|| url.to_string())
    })
}

fn last_line(screen: &str) -> String {
    screen
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains(CLAUDE_TOKEN_PREFIX))
        .last()
        .unwrap_or("it stopped")
        .to_string()
}

/// The Claude accounts allowed on boxes with their unsealed box tokens, for a box's
/// `secrets.json` (`BoxSecretsFile::accounts`). Codex accounts are added by the boot path, which
/// refreshes their `auth.json` first (D6). Blocking.
pub(crate) fn injected_claude_accounts(state: &AppState) -> Vec<BoxInjectedAccount> {
    let store = read_store(&state.paths);
    let Ok(accounts) = accounts(state) else {
        return Vec::new();
    };
    accounts
        .into_iter()
        .filter(|(_, provider, _)| *provider == Provider::Claude)
        .filter_map(|(account_id, _, name)| {
            let login = store.logins.get(&account_id)?;
            if token_ended(login) {
                return None;
            }
            let sealed = login.sealed_token.as_ref()?;
            let value = crate::vault::unseal(&state.paths, sealed).ok()?;
            Some(BoxInjectedAccount {
                account_id,
                agent: "claude".to_string(),
                name,
                kind: "claudeBoxToken".to_string(),
                value,
            })
        })
        .collect()
}

fn token_end(login: &StoredLogin) -> Option<DateTime<Utc>> {
    login.token()?.ends_at()
}

fn token_ended(login: &StoredLogin) -> bool {
    login.token().is_some_and(|token| token.ended())
}

/// The Codex accounts allowed on boxes (their ids), for the boot path. Blocking.
pub(crate) fn allowed_codex_account_ids(state: &AppState) -> Vec<String> {
    read_store(&state.paths)
        .logins
        .into_iter()
        .filter(|(_, login)| login.agent == "codex")
        .map(|(account_id, _)| account_id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `claude setup-token` printed in a 160-column terminal (2026-11-07): the page's address
    /// whole in its OSC 8 link, then hard-wrapped at 160 columns as text.
    const PRINTED: &str = "Browser didn't open? Use the url below to sign in (c to copy)\x1b[39m\r\r\n\r\r\n\x1b]8;id=173tp6t;https://claude.com/cai/oauth/authorize?code=true&client_id=9d1c250a-e61b-44d9-88ed-5944d1962f5e&response_type=code&redirect_uri=https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback&scope=user%3Ainference&code_challenge=C1uM&code_challenge_method=S256&state=A96i\x07\x1b[38;2;102;102;102mhttps://claude.com/cai/oauth/authorize?code=true&client_id=9d1c250a-e61b-44d9-88ed-5944d1962f5e&response_type=code&redirect_uri=https%3A%2F%2Fplatform.claude.co\r\r\nm%2Foauth%2Fcode%2Fcallback&scope=user%3Ainference\x1b]8;;\x07\r\r\n";

    #[test]
    fn the_printed_page_is_read_whole_from_its_link_not_the_wrapped_text() {
        let url = approval_url(PRINTED.as_bytes()).unwrap();
        assert!(
            url.ends_with("code_challenge=C1uM&code_challenge_method=S256&state=A96i"),
            "{url}"
        );
        assert!(url.contains("platform.claude.com%2Foauth%2Fcode%2Fcallback"));
        assert_eq!(
            approval_url(b"no link here https://claude.com/cai/oauth/x"),
            None
        );
    }

    #[test]
    fn a_token_is_saved_only_for_the_account_it_belongs_to() {
        let person = |id: &str, organization: &str| Person {
            id: id.to_string(),
            email: format!("{id}@harbour-shop.example"),
            organization: organization.to_string(),
        };
        let people = [
            person("mara", "org-1"),
            person("jonas", "org-2"),
            person("team-a", "org-3"),
            person("team-b", "org-3"),
        ];
        let whose = |of: usize, says| asks(&people[of], &people, says);
        assert_eq!(whose(0, Some("org-1")), None);
        assert_eq!(
            whose(0, Some("org-2")),
            Some(Asks::Another(Some("jonas".to_string())))
        );
        // An account Ghostex doesn't know, and one of two that share an organization.
        assert_eq!(whose(0, Some("org-9")), Some(Asks::Another(None)));
        assert_eq!(whose(0, Some("org-3")), Some(Asks::Another(None)));
        assert_eq!(whose(2, Some("org-3")), Some(Asks::Unsure));
        assert_eq!(whose(0, None), Some(Asks::Unsure));
        assert_eq!(
            asks(&person("old", ""), &people, Some("org-1")),
            Some(Asks::Unsure)
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_browser_script_saves_the_page_claude_hands_it() {
        let dir = tempfile::tempdir().unwrap();
        // A quote in the folder's name must not break the script.
        let folder = dir.path().join("it's here");
        std::fs::create_dir(&folder).unwrap();
        let url_file = folder.join("url");
        let script = folder.join("browser");
        std::fs::write(&script, browser_script(&url_file)).unwrap();
        let page = "https://claude.com/cai/oauth/authorize?code=true&redirect_uri=http%3A%2F%2Flocalhost%3A52308%2Fcallback&state=a b";
        let status = std::process::Command::new("sh")
            .arg(&script)
            .arg(page)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read_to_string(&url_file).unwrap(),
            format!("{page}\n")
        );
    }

    /// A stand-in for `claude setup-token`: `sh -c <script> setup-token` notes its pid, then waits
    /// for an approval that never comes.
    #[cfg(unix)]
    #[test]
    fn cancel_stops_a_waiting_setup_token_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let script = format!("echo $$ > '{}'; exec sleep 600", pid_file.display());
        let argv = vec!["sh".to_string(), "-c".to_string(), script];
        let account_id = "test-cancel-stops-setup-token";
        let cancel = Arc::new(AtomicBool::new(false));
        set_run(
            account_id,
            Some(Run::Waiting {
                uses: Uses::BOXES,
                auth_url: None,
                cancel: cancel.clone(),
            }),
        );
        let run = {
            let cancel = cancel.clone();
            std::thread::spawn(move || run_setup_token(&argv, account_id, "", &cancel))
        };
        let started = Instant::now();
        let pid = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|text| text.trim().parse::<i32>().ok())
            {
                break pid;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the fake never started"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
        assert!(alive(pid));

        assert!(cancel_run(account_id));
        let cancelled_at = Instant::now();
        let outcome = run.join().unwrap();
        assert_eq!(outcome, Err(CANCELLED.to_string()));
        assert!(
            cancelled_at.elapsed() < Duration::from_secs(3),
            "took {:?}",
            cancelled_at.elapsed()
        );
        assert!(!alive(pid), "setup-token was left running");

        // The row goes back to how it was: no waiting run, and no error.
        settle_run(
            account_id,
            &cancel,
            outcome.map(|_| ()).map_err(Unsaved::from),
        );
        assert!(runs().lock().unwrap().get(account_id).is_none());
    }

    #[test]
    fn a_run_that_ends_settles_only_its_own_row() {
        let account_id = "test-settle-own-row";
        let waiting = |cancel: &Arc<AtomicBool>| Run::Waiting {
            uses: Uses::BOXES,
            auth_url: None,
            cancel: cancel.clone(),
        };
        let state = || match runs().lock().unwrap().get(account_id) {
            None => "none".to_string(),
            Some(Run::Waiting { .. }) => "waiting".to_string(),
            Some(Run::Failed(message, _)) => format!("failed: {message}"),
            Some(_) => "other".to_string(),
        };

        // A failure is kept for the row.
        let first = Arc::new(AtomicBool::new(false));
        set_run(account_id, Some(waiting(&first)));
        settle_run(account_id, &first, Err("timed out".to_string().into()));
        assert_eq!(state(), "failed: timed out");
        // Cancel with nothing waiting does nothing to the saved login.
        assert!(!cancel_run(account_id));
        assert_eq!(state(), "none");

        // Cancelled, then allowed again: the old run's end leaves the new one waiting.
        let old = Arc::new(AtomicBool::new(false));
        set_run(account_id, Some(waiting(&old)));
        assert!(cancel_run(account_id));
        assert!(old.load(Ordering::SeqCst));
        let new = Arc::new(AtomicBool::new(false));
        set_run(account_id, Some(waiting(&new)));
        settle_run(account_id, &old, Err(CANCELLED.to_string().into()));
        assert_eq!(state(), "waiting");
        settle_run(account_id, &new, Ok(()));
        assert_eq!(state(), "none");
    }

    #[cfg(unix)]
    #[test]
    fn the_handoff_reads_the_page_and_cleans_up() {
        let handoff = BrowserHandoff::new().unwrap();
        assert_eq!(handoff.url(), None);
        std::fs::write(
            handoff.url_file(),
            "https://claude.com/cai/oauth/authorize?x=1\n",
        )
        .unwrap();
        assert_eq!(
            handoff.url().as_deref(),
            Some("https://claude.com/cai/oauth/authorize?x=1")
        );
        let dir = handoff.dir.clone();
        drop(handoff);
        assert!(!dir.exists());
    }
}
