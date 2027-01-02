//! `/api/accountTokenRemote {op, …}`: what the user's computer that made a Claude account's token
//! tells this one. Only gxserver itself sends it, never the relay, and only a connected computer is
//! answered.
//!
//! | op | does |
//! | --- | --- |
//! | `save` | keeps the token, and where the account has no login here saves it as one in Claude Swap |
//! | `drop` | forgets it, and removes that login again, if the account still holds exactly it |
//! | `about` | says what became of the tokens that computer sent (about.rs) |
//! | `usage` | keeps the other computer's usage reading of the account (usage.rs) |

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ghostex_gx_protocol::year_sign_in::TokenUse;
use serde_json::{json, Map, Value};

use super::held::{self, Held};
use super::night_cover;
use super::usage;
use crate::accounts::{
    claude_resets, default_login, endpoint, helpers, model::*, queued_switch, restore, runtime,
    store,
};
use crate::cloud_boxes::long_token as tokens;
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;
use crate::server::AppState;

pub(crate) const ENDPOINT: &str = "/api/accountTokenRemote";

const SWAP_TIMEOUT: Duration = Duration::from_secs(40);

/// One change of a login here at a time.
static CHANGING: Mutex<()> = Mutex::new(());

pub(super) fn changing() -> std::sync::MutexGuard<'static, ()> {
    CHANGING.lock().unwrap_or_else(|e| e.into_inner())
}

/// `None` while a login is being changed, by this thread too.
pub(crate) fn try_changing() -> Option<std::sync::MutexGuard<'static, ()>> {
    match CHANGING.try_lock() {
        Ok(changing) => Some(changing),
        Err(std::sync::TryLockError::Poisoned(changing)) => Some(changing.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// BLOCKING.
pub(crate) fn handle(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let Principal::Peer {
        server_id, name, ..
    } = caller
    else {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only another computer's Ghostex uses this.".to_string(),
        });
    };
    let op = text(params, "op");
    if op == "about" {
        return Ok(super::about::answer(state, server_id));
    }
    if op == "readUsage" {
        return usage::answer_read_usage(state, server_id, params);
    }
    // CDXC:Security 2026-12-28 WHY:
    // A link that only lets the two computers' agents talk (`ghostex computers add`) counts as a
    // `Peer` too. A login may come only from a computer the user's own app connected, as this
    // computer sends one only there (`send::reachable`).
    if op == "save" && !crate::connected_computers::app_connected(server_id) {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Connect the two computers in Settings › Devices first.".to_string(),
        });
    }
    let id = text(params, "accountId");
    let kept = if op == "drop" {
        drop_kept(state, server_id, id, text(params, "madeAt"))?
    } else {
        None
    };
    let _changing = changing();
    let answer = match op {
        "save" => save(state, server_id, name, params),
        "drop" => drop_token(state, server_id, params).map(|answer| match (answer, kept) {
            (_, Some("inUse")) => "inUse",
            ("notHeld", Some(kept)) => kept,
            // Asked again while a chat still runs on it, or the slot couldn't be read.
            ("notHeld", None) if night_cover::still_has(id) => "inUse",
            _ => answer,
        }),
        "usage" => usage::take(state, server_id, name, params),
        _ => Err(DomainStateError::bad_request(
            "This Ghostex doesn't know that request.",
        )),
    }?;
    // `keeps`: this Ghostex looks for a dropped token everywhere it may have kept one.
    Ok(json!({ "state": answer, "keeps": true }))
}

pub(super) fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// An account as Claude Swap lists it.
pub(super) struct SwapRow {
    pub(super) slot: String,
    pub(super) email: String,
    pub(super) organization: String,
    pub(super) organization_name: String,
    pub(super) account_uuid: String,
}

/// The slot whose account is `identity` (a saved account's `email:organization`).
pub(super) fn swap_row(home: &Path, identity: &str) -> Option<SwapRow> {
    find_row(home, |row| row.identity() == identity)
}

/// The slot of a Claude account's id, also when the account is no longer saved in Ghostex.
pub(super) fn slot_of(home: &Path, account_id: &str) -> Option<SwapRow> {
    find_row(home, |row| {
        endpoint::id_of(Provider::Claude, &row.identity()) == account_id
    })
}

fn find_row(home: &Path, is_it: impl Fn(&SwapRow) -> bool) -> Option<SwapRow> {
    let raw = std::fs::read(claude_resets::swap_root(home).join("sequence.json")).ok()?;
    let data: Value = serde_json::from_slice(&raw).ok()?;
    data["accounts"]
        .as_object()?
        .iter()
        .find_map(|(slot, row)| {
            let field = |key: &str| row[key].as_str().unwrap_or_default().to_string();
            let row = SwapRow {
                slot: slot.clone(),
                email: field("email"),
                organization: field("organizationUuid"),
                organization_name: field("organizationName"),
                account_uuid: field("uuid"),
            };
            (is_it(&row) && slot.bytes().all(|byte| byte.is_ascii_digit()) && is_plain(&row.email))
                .then_some(row)
        })
}

impl SwapRow {
    /// For an account Claude Swap doesn't list yet, by its `identity`.
    pub(super) fn new(identity: &str) -> Option<Self> {
        let (email, organization) = identity.split_once(':')?;
        (email.contains('@') && is_plain(email) && is_plain(organization)).then(|| Self {
            slot: String::new(),
            email: email.to_string(),
            organization: organization.to_string(),
            organization_name: String::new(),
            account_uuid: String::new(),
        })
    }

    pub(super) fn identity(&self) -> String {
        format!("{}:{}", self.email.to_lowercase(), self.organization)
    }
}

/// Safe in the file names Claude Swap makes from it.
fn is_plain(value: &str) -> bool {
    !value.contains(['/', '\\', '\0']) && !value.contains("..")
}

/// What a slot holds.
#[derive(Debug, PartialEq)]
pub(super) enum Login {
    Nothing,
    /// A login whose tokens are empty, as signing out leaves it.
    SignedOut,
    /// A one-year token, by its SHA-256.
    Token(String),
    /// A sign-in Claude renews, or might.
    SignIn,
}

fn unread() -> DomainStateError {
    DomainStateError::bad_request(
        "The account's saved login couldn't be read. Check that the computer is unlocked and the saved login is accessible and intact.",
    )
}

/// Reads the account's newest login afresh, also one that only a chat's Claude has so far
/// ([`bring_home`] puts that into the slot).
pub(super) fn login(home: &Path, row: &SwapRow) -> Result<Login, DomainStateError> {
    claude_resets::forget_keychain_reads();
    restore::newest_login(home, &row.slot, &row.email)
        .map(kind)
        .map_err(|()| unread())
}

/// What Claude Swap's own copy is, which can still be a token after the user signed in in a chat.
pub(super) fn saved(home: &Path, row: &SwapRow) -> Result<Login, DomainStateError> {
    claude_resets::forget_keychain_reads();
    restore::saved_login(home, &row.slot, &row.email)
        .map(kind)
        .map_err(|()| unread())
}

/// Puts a sign-in that only a chat's Claude had into the slot, once no Claude runs there: true when
/// it did. The caller holds [`changing`].
pub(super) fn bring_home(home: &Path, row: &SwapRow) -> Result<bool, DomainStateError> {
    if row.slot.is_empty() {
        return Ok(false);
    }
    if restore::bring_home(home, &row.slot, &row.email).map_err(|()| unread())? {
        return Ok(true);
    }
    if saved(home, row)? == Login::SignIn || is_only_in_chat(home, row)? {
        return Ok(false);
    }
    // `cswap switch` saves what `~/.claude` holds into the slot it leaves. A one-year token there
    // names no account, so it can land on a newer sign-in, which is then only in the slot's
    // previous copy. Anywhere else that copy is the ended sign-in a token took the place of.
    if !night_cover::has_sign_in(&endpoint::id_of(Provider::Claude, &row.identity())) {
        return Ok(false);
    }
    let previous = restore::previous_login(home, &row.slot, &row.email)
        .filter(|login| kind(Some(login.clone())) == Login::SignIn)
        .filter(|login| restore::is_new_sign_in(login))
        .and_then(|login| serde_json::from_str(&login).ok());
    let Some(login) = previous else {
        return Ok(false);
    };
    night_cover::import(home, row, login, true)?;
    Ok(saved(home, row)? == Login::SignIn)
}

/// Whether the account's newest sign-in is only in a chat's Claude so far.
pub(super) fn is_only_in_chat(home: &Path, row: &SwapRow) -> Result<bool, DomainStateError> {
    if row.slot.is_empty() {
        return Ok(false);
    }
    restore::is_only_in_profile(home, &row.slot, &row.email).map_err(|()| unread())
}

/// The login never leaves this function.
pub(super) fn kind(login: Option<String>) -> Login {
    let Some(login) = login else {
        return Login::Nothing;
    };
    let value: Value = serde_json::from_str(&login).unwrap_or(Value::Null);
    let oauth = &value["claudeAiOauth"];
    let filled = |key: &str| oauth[key].as_str().filter(|value| !value.is_empty());
    // As Claude Swap tells them apart: a setup token has no refresh token and may only talk to
    // Claude. An API key or anything unknown counts as a sign-in, which nothing here replaces.
    let only_inference = oauth["scopes"]
        .as_array()
        .is_some_and(|scopes| scopes.len() == 1 && scopes[0] == "user:inference");
    let now = chrono::Utc::now().timestamp_millis();
    let over = |key: &str| oauth[key].as_i64().is_some_and(|at| at <= now);
    match (filled("accessToken"), filled("refreshToken")) {
        (Some(token), None) if only_inference => Login::Token(held::fingerprint(token)),
        (None, None) if oauth.is_object() => Login::SignedOut,
        // Its own last day has passed: Claude can't renew it any more.
        _ if over("expiresAt") && over("refreshTokenExpiresAt") => Login::SignedOut,
        _ => Login::SignIn,
    }
}

/// Reading and changing logins is off while the user chose Don't allow in Settings › Accounts.
pub(super) fn swap_allowed(home: &Path) -> Result<std::path::PathBuf, DomainStateError> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return Err(DomainStateError::bad_request(
            "Ghostex isn't allowed to read agent sign-ins there. Allow it in Settings › Accounts on that computer.",
        ));
    }
    helpers::executable(home, Provider::Claude.helper()).ok_or_else(|| {
        DomainStateError::bad_request(
            "Claude Swap isn't installed there. Install it in Settings › Accounts on that computer.",
        )
    })
}

fn save(
    state: &AppState,
    server_id: &str,
    from_name: &str,
    params: &Map<String, Value>,
) -> Result<&'static str, DomainStateError> {
    let home = &state.paths.home_dir;
    let token = text(params, "token");
    let (email, organization) = (text(params, "email"), text(params, "organizationUuid"));
    let token_ok = token.starts_with("sk-ant-oat")
        && (30..=512).contains(&token.len())
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    let names_ok = (3..=254).contains(&email.len())
        && email.contains('@')
        && organization.len() <= 64
        && is_plain(email)
        && is_plain(organization)
        && !email
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control());
    if !token_ok || !names_ok {
        return Err(DomainStateError::bad_request(
            "The account's token arrived incomplete.",
        ));
    }
    let swap = swap_allowed(home)?;
    let identity = format!("{}:{organization}", email.to_lowercase());
    let id = endpoint::id_of(Provider::Claude, &identity);
    let sent = held::fingerprint(token);
    let existing = swap_row(home, &identity);
    let holds = existing.as_ref().map(|row| login(home, row)).transpose()?;
    // A Ghostex from before the wizard says nothing about the use, and wants the token only where
    // no sign-in is.
    let uses = Some(text(params, "use")).filter(|uses| !uses.is_empty());
    if uses.is_none() && night_cover::is_covered(&id) {
        // Another computer's one-year sign-in serves the account, and its normal one may be locked
        // away: this one would replace it for good.
        return Ok("signedInThere");
    }
    if let Some(uses) = uses {
        // The newest one counts, so one from the future could never be replaced.
        let made_at = chrono::DateTime::parse_from_rfc3339(text(params, "madeAt")).ok();
        let latest = chrono::Utc::now() + chrono::Duration::days(1);
        if made_at.is_none_or(|at| at > latest) {
            return Err(DomainStateError::bad_request(
                "The two computers' clocks don't agree. Check the date on both.",
            ));
        }
        let sent_by = tokens::TokenFrom {
            server_id: server_id.to_string(),
            name: from_name.to_string(),
        };
        let sent = tokens::SentToken {
            value: token,
            made_at: text(params, "madeAt"),
            ends_at: Some(text(params, "endsAt")).filter(|at| !at.is_empty()),
            picked_at: text(params, "pickedAt"),
            sure: params.get("sure").and_then(Value::as_bool) == Some(true),
        };
        let uses = TokenUse::from_wire(uses);
        if tokens::keep_sent(&state.paths, &id, sent_by, sent, uses)
            .map_err(DomainStateError::bad_request)?
        {
            record_save(server_id, from_name, email);
        }
        // The account has a login here, or had one: night_cover.rs puts the token in its place
        // once it is over, and the account stays when the token goes.
        let on_default_login = claude_resets::default_login_matches(home, email, organization)
            && !default_login::default_login_signed_out(home);
        let has_own = match &holds {
            None => on_default_login,
            Some(Login::SignIn | Login::SignedOut | Login::Nothing) => true,
            Some(Login::Token(_)) => night_cover::is_covered(&id),
        };
        if has_own {
            night_cover::wake();
            let changes = holds == Some(Login::SignIn)
                && !on_default_login
                && tokens::here(&id).is_some_and(|here| here.changes);
            return Ok(if night_cover::on(&id).is_some() {
                "saved"
            } else if changes {
                "changing"
            } else {
                "standsBy"
            });
        }
    }
    // Claude Swap looks at its own copy only, and would delete a sign-in made in a chat.
    if let Some(row) = &existing {
        if bring_home(home, row)? || is_only_in_chat(home, row)? {
            state.accounts.invalidate();
            return Ok("signedInThere");
        }
    }
    let replaces = existing
        .as_ref()
        .and_then(|row| restore::newest_login(home, &row.slot, &row.email).ok()?)
        .and_then(|login| restore::lineage(&login));
    match &holds {
        // Already here: an answer that got lost on the way back.
        Some(Login::Token(fingerprint)) if *fingerprint == sent => {}
        None if claude_resets::default_login_matches(home, email, organization)
            && !default_login::default_login_signed_out(home) =>
        {
            return Ok("signedInThere");
        }
        _ => {
            // CDXC:AgentProviders 2026-12-27 WHY: `--force` puts the token over whatever the slot
            // holds, so it is passed only where that is another token or nothing. Without it Claude
            // Swap keeps a sign-in as it is and says it skipped the account (it replaces only one it
            // knows can never renew again).
            let force = matches!(holds, Some(Login::Token(_) | Login::Nothing));
            let filed = existing.as_ref().map_or(email, |row| row.email.as_str());
            let login = match &existing {
                Some(row) => with_the_rest(home, row, token_login(token))?,
                None => token_login(token),
            };
            let envelope = envelope(filed, organization, login, params);
            let mut arguments = vec!["import", "-"];
            if force {
                arguments.push("--force");
            }
            let said = run_swap(home, &swap, &arguments, envelope.to_string().as_bytes())
                .filter(|said| said.ok)
                .ok_or_else(|| {
                    DomainStateError::bad_request(
                        "Claude Swap there couldn't save the token. Update Claude Swap in Settings › Accounts on that computer, then try again.",
                    )
                })?;
            claude_resets::forget_keychain_reads();
            if said.output.contains("Skipped ") {
                state.accounts.invalidate();
                let ended = state
                    .accounts
                    .refresh(home, true)
                    .accounts
                    .iter()
                    .any(|found| found.identity == identity && found.status == "loginRequired");
                return Ok(if ended {
                    "signInEnded"
                } else {
                    "signedInThere"
                });
            }
        }
    }
    let row = swap_row(home, &identity).ok_or_else(|| {
        DomainStateError::bad_request("Claude Swap there didn't keep the token. Try again.")
    })?;
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    if let Some(replaced) = replaces {
        if saved(home, &row)? == Login::Token(sent.clone()) {
            night_cover::note_replaced(&db, replaced)?;
        }
    }
    if let Some(before) = held::find_any(&id).filter(|held| held.token_sha256 != sent) {
        night_cover::note_earlier(&db, &id, &before.token_sha256)?;
    }
    let known = uses.is_some() || held::find(&id).is_some_and(|held| held.token_sha256 == sent);
    held::keep(
        &db,
        &id,
        Some(Held {
            account_id: id.clone(),
            identity: identity.clone(),
            from: server_id.to_string(),
            from_name: from_name.to_string(),
            token_sha256: sent,
            ends_at: Some(text(params, "endsAt"))
                .filter(|at| !at.is_empty())
                .map(str::to_string),
            left: false,
        }),
    )?;
    if !known {
        record_save(server_id, from_name, email);
    }
    add_account(state, &db, &id, &row.slot, params)?;
    Ok("saved")
}

fn record_save(server_id: &str, from_name: &str, email: &str) {
    crate::audit::record(
        crate::audit::Action::new(
            "accounts.longTokenSave",
            "Saved a Claude account's one-year sign-in from another computer",
        )
        .target(email),
        crate::audit::Actor::ConnectedComputer {
            server_id: server_id.to_string(),
            name: from_name.to_string(),
        },
        crate::audit::Outcome::Done,
        None,
    );
}

/// Adds the account to Ghostex as a sign-in does, unless the user turned it off here. A new one
/// that is only picked by hand on the computer that sent it (`manual`, `rigid`) is so here too.
pub(super) fn add_account(
    state: &AppState,
    db: &rusqlite::Connection,
    id: &str,
    slot: &str,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    state.accounts.invalidate();
    let saved = store::read(db)?
        .accounts
        .into_iter()
        .find(|account| account.id == id);
    if saved.as_ref().is_some_and(|account| account.user_disabled) {
        return Ok(());
    }
    let register = json!({
        "operation": "register",
        "provider": "claude",
        "selector": slot,
        "id": id,
        "shareHistory": true,
        "signedIn": true,
    });
    endpoint::dispatch(state, register.as_object().expect("an object"))?;
    let is = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    if saved.is_none() && is("manual") {
        let _gate = state.accounts.mutation_gate();
        let mut registry = store::read(db)?;
        if let Some(account) = registry.accounts.iter_mut().find(|saved| saved.id == id) {
            account.eligible = false;
            account.rigid = is("rigid");
        }
        store::write(db, &registry)?;
    }
    Ok(())
}

/// Claude Swap's own export format with one account, whose login is `oauth`. `cswap add-token` can't name the
/// organization, which is part of what an account is.
pub(super) fn envelope(
    email: &str,
    organization: &str,
    login: Map<String, Value>,
    params: &Map<String, Value>,
) -> Value {
    let (organization_name, account_uuid) = (
        text(params, "organizationName"),
        text(params, "accountUuid"),
    );
    json!({
        "version": 1,
        "encrypted": false,
        "accounts": [{
            "number": 1,
            "email": email,
            "uuid": account_uuid,
            "organizationUuid": organization,
            "organizationName": organization_name,
            "credentials": login,
            "config": {
                "oauthAccount": {
                    "emailAddress": email,
                    "accountUuid": account_uuid,
                    "organizationUuid": organization,
                    "organizationName": organization_name,
                },
            },
        }],
    })
}

/// A token as Claude Swap and Claude keep it.
pub(super) fn token_login(token: &str) -> Map<String, Value> {
    let oauth = json!({ "accessToken": token, "scopes": ["user:inference"] });
    Map::from_iter([("claudeAiOauth".to_string(), oauth)])
}

/// `login` with what Claude keeps beside the login the slot has now, such as the user's sign-ins
/// to MCP servers, which would otherwise be gone with it.
pub(super) fn with_the_rest(
    home: &Path,
    row: &SwapRow,
    login: Map<String, Value>,
) -> Result<Map<String, Value>, DomainStateError> {
    if row.slot.is_empty() {
        return Ok(login);
    }
    let mut all = restore::beside_login(home, &row.slot).map_err(|()| {
        DomainStateError::bad_request("The account's saved login couldn't be read.")
    })?;
    all.extend(login);
    Ok(all)
}

/// The account's token from `server_id`, and the slot that should hold it.
fn held_slot(
    state: &AppState,
    server_id: &str,
    account_id: &str,
) -> Option<(Held, Option<SwapRow>)> {
    let held = held::find_any(account_id).filter(|held| held.from == server_id)?;
    let row = swap_row(&state.paths.home_dir, &held.identity);
    Some((held, row))
}

/// Forgets the account's kept token when `server_id` sent it, and takes it out of the account's
/// login: "dropped", or "inUse" while something here still has it. `None` when it didn't. Not
/// under [`changing`], which the second part takes itself.
fn drop_kept(
    state: &AppState,
    server_id: &str,
    id: &str,
    made_at: &str,
) -> Result<Option<&'static str>, DomainStateError> {
    let sent = tokens::views(&state.paths)
        .remove(id)
        .is_some_and(|view| match view.from {
            Some(from) => from.server_id == server_id,
            // A Ghostex from before the wizard ran here since and dropped the sender's name.
            None => {
                !made_at.is_empty() && tokens::made_at(&state.paths, id).as_deref() == Some(made_at)
            }
        });
    if !sent {
        return Ok(None);
    }
    let forget = || tokens::end(&state.paths, id);
    // The check can have found it right and put a cover beside the held record.
    let gone = if held::find(id).is_none() || night_cover::is_covered(id) {
        night_cover::end(state, id, forget)? || night_cover::is_gone_soon(id)
    } else {
        forget().map_err(DomainStateError::bad_request)?;
        true
    };
    // Computers this one had sent an earlier token drop that too.
    super::send::wake();
    Ok(Some(if gone { "dropped" } else { "inUse" }))
}

/// Whether these credentials are the token `sha256`.
fn is_token(login: &str, sha256: &str) -> bool {
    serde_json::from_str::<Value>(login).is_ok_and(|login| {
        login["claudeAiOauth"]["accessToken"]
            .as_str()
            .is_some_and(|token| held::fingerprint(token) == sha256)
    })
}

/// Deletes Claude Swap's copy of the slot's login before this one, if it is the token `sha256`.
pub(super) fn forget_previous(home: &Path, row: &SwapRow, sha256: &str) {
    claude_resets::forget_keychain_reads();
    restore::forget_previous_login(home, &row.slot, &row.email, |login| is_token(login, sha256));
}

/// Whether the token `sha256` is still in the slot's session profile, where a Claude that started
/// on it has it from. One that can't be read now counts as the token, until it can.
pub(super) fn on_profile(home: &Path, row: &SwapRow, sha256: &str) -> bool {
    restore::profile_credentials(home, &row.slot).map_or(true, |login| {
        login.is_some_and(|login| is_token(&login, sha256))
    })
}

/// Whether the computer's own `~/.claude` login is the token `sha256`: `cswap switch` copies a
/// slot's login there, and Ghostex only puts a new sign-in of the same account over it
/// (`default_login::follow_new_sign_in`). As [`on_profile`] where it can't be read.
pub(super) fn on_default(home: &Path, sha256: &str) -> bool {
    claude_resets::forget_keychain_reads();
    restore::default_login(home).map_or(true, |login| {
        login.is_some_and(|login| is_token(&login, sha256))
    })
}

fn drop_token(
    state: &AppState,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<&'static str, DomainStateError> {
    let home = &state.paths.home_dir;
    let id = text(params, "accountId");
    let Some((held, row)) = held_slot(state, server_id, id) else {
        return Ok("notHeld");
    };
    let swap = swap_allowed(home)?;
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let Some(row) = row else {
        // `cswap remove` worked and the rest didn't.
        let saved = store::read(&db)?
            .accounts
            .into_iter()
            .find(|saved| saved.id == id);
        if let (Some(saved), Some(row)) = (saved, SwapRow::new(&held.identity)) {
            if !saved.selector.is_empty() && !held.left {
                let slot = saved.selector;
                sign_out(state, &db, &held, &SwapRow { slot, ..row })?;
            }
        }
        if on_default(home, &held.token_sha256) || !night_cover::earlier_gone(home, id, None)? {
            return Ok("inUse");
        }
        held::keep(&db, id, None)?;
        night_cover::forget_earlier(&db, id)?;
        return Ok("dropped");
    };
    bring_home(home, &row)?;
    let holds = login(home, &row)?;
    // With a cover the slot is this computer's own, and an earlier token there too.
    let is_ours = matches!(&holds, Login::Token(sha) if *sha == held.token_sha256
        || (!night_cover::is_covered(id) && night_cover::is_earlier(id, sha)));
    if is_ours && night_cover::give_way(state, &db, id, &row, &held.token_sha256)? {
        // The next try finds it gone from the slot.
        return Ok("inUse");
    }
    if !is_ours {
        // The user signed in here since, or put a token of their own there. A chat may still run
        // on the sent one, or the new sign-in is only with a Claude that runs.
        let gone = night_cover::clear(home, &row, &held.token_sha256)?
            && night_cover::earlier_gone(home, id, Some(&row))?;
        return Ok(if !gone {
            // So that a sign-in the token lands on again is found.
            if holds == Login::SignIn && !held.left {
                held::keep(&db, id, Some(Held { left: true, ..held }))?;
            }
            "inUse"
        } else {
            held::keep(&db, id, None)?;
            night_cover::forget_earlier(&db, id)?;
            if holds == Login::Nothing {
                "notHeld"
            } else {
                "signedInThere"
            }
        });
    }
    // It asks once whether to remove the account.
    let said = run_swap(home, &swap, &["remove", &row.slot], b"y\n");
    claude_resets::forget_keychain_reads();
    if swap_row(home, &row.identity()).is_some() {
        if said.is_some_and(|said| said.output.contains("live session-mode")) {
            return Ok("inUse");
        }
        return Err(DomainStateError::bad_request(
            "Claude Swap there couldn't remove the token.",
        ));
    }
    sign_out(state, &db, &held, &row)?;
    if on_default(home, &held.token_sha256) || !night_cover::earlier_gone(home, id, None)? {
        return Ok("inUse");
    }
    held::keep(&db, id, None)?;
    night_cover::forget_earlier(&db, id)?;
    Ok("dropped")
}

/// The account's row goes back to one that has no login on this computer.
///
/// CDXC:SettingsSync 2026-12-27 WHY:
/// Removing the row would remove the account from every computer that syncs settings with this
/// one, the computer it is signed in on included. So it stays as an account that came from that
/// computer (`synced`), as settings sync itself adds one.
fn sign_out(
    state: &AppState,
    db: &rusqlite::Connection,
    held: &Held,
    row: &SwapRow,
) -> Result<(), DomainStateError> {
    let id = &held.account_id;
    // First, or the next registry read would give the row its old slot back (moved_slots.rs).
    runtime::update_snapshot(|snapshot| {
        snapshot
            .accounts
            .retain(|found| endpoint::account_id(found) != *id);
    });
    {
        let _gate = state.accounts.mutation_gate();
        let repository = DomainRepository::new(db, &state.metadata.server_id);
        queued_switch::drop_for_account(&repository, id, queued_switch::REMOVED)?;
        let mut registry = store::read(db)?;
        if let Some(saved) = registry.accounts.iter_mut().find(|saved| saved.id == *id) {
            saved.selector = String::new();
            saved.login_expired_at = None;
            saved.synced = Some(SyncedAccount {
                from: held.from_name.clone(),
                number: row.slot.clone(),
                email: row.email.clone(),
            });
        }
        registry.new_session_accounts.retain(
            |_, choice| !matches!(choice, NewSessionAccount::Pinned { id: pinned } if pinned == id),
        );
        registry.last_used_accounts.retain(|_, last| last != id);
        store::write(db, &registry)?;
    }
    crate::accounts::epoch::bump(id);
    state.accounts.invalidate();
    endpoint::meters_changed(state);
    Ok(())
}

pub(super) struct Said {
    pub(super) ok: bool,
    output: String,
}

/// Runs Claude Swap with `input` on its stdin. What it prints is only looked at here: it names the
/// account's email.
pub(super) fn run_swap(home: &Path, swap: &Path, arguments: &[&str], input: &[u8]) -> Option<Said> {
    let mut command = crate::platform::process::background_command(swap);
    command
        .args(arguments)
        .env("HOME", home)
        // A pipe's encoding follows the locale on Windows; the account's name may not fit it.
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.env("USERPROFILE", home);
    let mut child = command.spawn().ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut said = String::new();
            if let Some(pipe) = pipe {
                let _ = pipe.take(64 * 1024).read_to_string(&mut said);
            }
            said
        })
    };
    let out = read(child.stdout.take().map(|pipe| Box::new(pipe) as _));
    let errors = read(child.stderr.take().map(|pipe| Box::new(pipe) as _));
    let deadline = Instant::now() + SWAP_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut output = out.join().unwrap_or_default();
    output.push_str(&errors.join().unwrap_or_default());
    Some(Said {
        ok: status.success(),
        output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> SwapRow {
        SwapRow {
            slot: "1".to_string(),
            email: "a@example.com".to_string(),
            organization: "org-1".to_string(),
            organization_name: "Org".to_string(),
            account_uuid: "uuid-1".to_string(),
        }
    }

    #[test]
    fn login_never_reports_nothing_for_unreadable_empty_or_corrupt_enc() {
        use base64::Engine;
        let tmp = tempfile::tempdir().unwrap();
        let swap_root = claude_resets::swap_root(tmp.path());
        let creds_dir = swap_root.join("credentials");
        std::fs::create_dir_all(&creds_dir).unwrap();
        let enc = creds_dir.join(".creds-1-a@example.com.enc");
        let r = row();

        // Missing .enc -> Login::Nothing.
        assert_eq!(login(tmp.path(), &r).unwrap(), Login::Nothing);

        // Empty .enc -> error (must NOT lead to `cswap import --force`).
        std::fs::write(&enc, "  \n").unwrap();
        assert!(login(tmp.path(), &r).is_err());

        // Corrupt base64 .enc -> error (must NOT lead to `--force`).
        std::fs::write(&enc, "!!!not-base64!!!").unwrap();
        assert!(login(tmp.path(), &r).is_err());

        // Valid setup token -> Login::Token(_).
        let token_json =
            r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat-12345","scopes":["user:inference"]}}"#;
        std::fs::write(
            &enc,
            base64::engine::general_purpose::STANDARD.encode(token_json),
        )
        .unwrap();
        assert_eq!(
            login(tmp.path(), &r).unwrap(),
            Login::Token(held::fingerprint("sk-ant-oat-12345"))
        );

        // Unreadable .enc (directory at path, plus chmod 000 on Unix) -> Err (must NOT lead to `--force`).
        std::fs::remove_file(&enc).unwrap();
        std::fs::create_dir(&enc).unwrap();
        assert!(login(tmp.path(), &r).is_err());
        std::fs::remove_dir(&enc).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&enc, "e30=").unwrap();
            std::fs::set_permissions(&enc, std::fs::Permissions::from_mode(0o000)).unwrap();
            let result = login(tmp.path(), &r);
            std::fs::set_permissions(&enc, std::fs::Permissions::from_mode(0o600)).unwrap();
            // Skip assertion only if running as root where mode 000 stays readable.
            if unsafe { libc::geteuid() } != 0 {
                assert!(result.is_err());
            }
        }
    }
}
