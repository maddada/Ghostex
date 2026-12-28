//! `/api/accountTokenRemote {op, …}`: what the user's computer that made a Claude account's token
//! tells this one. Only gxserver itself sends it, never the relay, and only a connected computer is
//! answered.
//!
//! | op | does |
//! | --- | --- |
//! | `save` | keeps the token, and where the account has no login here saves it as one in Claude Swap |
//! | `drop` | forgets it, and removes that login again, if the account still holds exactly it |
//! | `about` | says what became of the tokens that computer sent (about.rs) |
//! | `usage` | gives Claude Swap the other computer's usage reading of the account |

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ghostex_gx_protocol::year_sign_in::TokenUse;
use serde_json::{json, Map, Value};

use super::held::{self, Held};
use super::night_cover;
use crate::accounts::{
    claude_resets, default_login, endpoint, helpers, model::*, queued_switch, restore, runtime,
    store, usage_screen,
};
use crate::cloud_boxes::long_token as tokens;
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;
use crate::server::AppState;

pub(crate) const ENDPOINT: &str = "/api/accountTokenRemote";

/// Claude Swap goes by a reading this long, so chats still see limits when one is late.
const USAGE_HOLD: Duration = Duration::from_secs(15 * 60);
const SWAP_TIMEOUT: Duration = Duration::from_secs(40);

/// One change of a login here at a time.
static CHANGING: Mutex<()> = Mutex::new(());

pub(super) fn changing() -> std::sync::MutexGuard<'static, ()> {
    CHANGING.lock().unwrap_or_else(|e| e.into_inner())
}

/// BLOCKING.
pub(crate) fn handle(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let Principal::Peer { server_id, name } = caller else {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only another computer's Ghostex uses this.".to_string(),
        });
    };
    let op = text(params, "op");
    if op == "about" {
        return Ok(super::about::answer(state, server_id));
    }
    let kept = op == "drop" && drop_kept(state, server_id, text(params, "accountId"))?;
    let _changing = changing();
    let answer = match op {
        "save" => save(state, server_id, name, params),
        "drop" => match drop_token(state, server_id, params) {
            Ok("notHeld") if kept => Ok("dropped"),
            answer => answer,
        },
        "usage" => usage(state, server_id, params),
        _ => Err(DomainStateError::bad_request(
            "This Ghostex doesn't know that request.",
        )),
    }?;
    Ok(json!({ "state": answer }))
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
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
            (row.identity() == identity
                && slot.bytes().all(|byte| byte.is_ascii_digit())
                && is_plain(&row.email))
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
    /// A sign-in Claude renews.
    SignIn,
}

/// Reads the slot's saved login afresh. The login never leaves this function.
pub(super) fn login(home: &Path, row: &SwapRow) -> Result<Login, DomainStateError> {
    claude_resets::forget_keychain_reads();
    let saved = restore::saved_login(home, &row.slot, &row.email).map_err(|()| {
        DomainStateError::bad_request(
            "The account's saved login couldn't be read from the Keychain. Unlock the computer, then try again.",
        )
    })?;
    let Some(saved) = saved else {
        return Ok(Login::Nothing);
    };
    let value: Value = serde_json::from_str(&saved).unwrap_or(Value::Null);
    let oauth = &value["claudeAiOauth"];
    let filled = |key: &str| oauth[key].as_str().filter(|value| !value.is_empty());
    // As Claude Swap tells them apart: a setup token has no refresh token and may only talk to
    // Claude. An API key or anything unknown counts as a sign-in, which nothing here replaces.
    let only_inference = oauth["scopes"]
        .as_array()
        .is_some_and(|scopes| scopes.len() == 1 && scopes[0] == "user:inference");
    Ok(match (filled("accessToken"), filled("refreshToken")) {
        (Some(token), None) if only_inference => Login::Token(held::fingerprint(token)),
        (None, None) if oauth.is_object() => Login::SignedOut,
        _ => Login::SignIn,
    })
}

/// Reading and changing logins is off while the user chose Don't allow in Settings › Accounts.
fn swap_allowed(home: &Path) -> Result<std::path::PathBuf, DomainStateError> {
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
    if let Some(uses) = uses {
        let sent_by = tokens::TokenFrom {
            server_id: server_id.to_string(),
            name: from_name.to_string(),
        };
        let sent = tokens::SentToken {
            value: token,
            made_at: text(params, "madeAt"),
            ends_at: Some(text(params, "endsAt")).filter(|at| !at.is_empty()),
        };
        let uses = TokenUse::from_wire(uses);
        if tokens::keep_sent(&state.paths, &id, sent_by, sent, uses)
            .map_err(DomainStateError::bad_request)?
        {
            record_save(server_id, from_name, email);
        }
        // The account has a login here, or had one: night_cover.rs puts the token in its place
        // once it is over, and the account stays when the token goes.
        let has_own = match &holds {
            None => {
                claude_resets::default_login_matches(home, email, organization)
                    && !default_login::default_login_signed_out(home)
            }
            Some(Login::SignIn | Login::SignedOut | Login::Nothing) => true,
            Some(Login::Token(_)) => night_cover::owns_slot(&id),
        };
        if has_own {
            night_cover::wake();
            let runs = night_cover::on(&id).is_some();
            return Ok(if runs { "saved" } else { "standsBy" });
        }
    }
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
            let oauth = json!({ "accessToken": token, "scopes": ["user:inference"] });
            let envelope = envelope(filed, organization, oauth, params);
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
    oauth: Value,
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
            "credentials": {
                "claudeAiOauth": oauth,
            },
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

/// The account's token from `server_id`, and the slot that should hold it.
fn held_slot(
    state: &AppState,
    server_id: &str,
    account_id: &str,
) -> Option<(Held, Option<SwapRow>)> {
    let held = held::find(account_id).filter(|held| held.from == server_id)?;
    let row = swap_row(&state.paths.home_dir, &held.identity);
    Some((held, row))
}

/// Forgets the account's kept token when `server_id` sent it, and takes it out of the account's
/// login. True when it was there. Not under [`changing`], which the second part takes itself.
fn drop_kept(state: &AppState, server_id: &str, id: &str) -> Result<bool, DomainStateError> {
    let sent = tokens::views(&state.paths)
        .remove(id)
        .and_then(|view| view.from)
        .is_some_and(|from| from.server_id == server_id);
    if sent {
        if held::find(id).is_none() {
            night_cover::end(state, id);
        }
        tokens::end(&state.paths, id).map_err(DomainStateError::bad_request)?;
        // Computers this one had sent an earlier token drop that too.
        super::send::wake();
    }
    Ok(sent)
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
        held::keep(&db, id, None)?;
        return Ok("notHeld");
    };
    match login(home, &row)? {
        Login::Token(fingerprint) if fingerprint == held.token_sha256 => {}
        // The user signed in here since, or put a token of their own there.
        Login::Token(_) | Login::SignIn | Login::SignedOut => {
            held::keep(&db, id, None)?;
            return Ok("signedInThere");
        }
        Login::Nothing => {
            held::keep(&db, id, None)?;
            return Ok("notHeld");
        }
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
    held::keep(&db, id, None)?;
    sign_out(state, &db, &held, &row)?;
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

fn usage(
    state: &AppState,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<&'static str, DomainStateError> {
    let home = &state.paths.home_dir;
    let id = text(params, "accountId");
    let Some((held, row)) = held_slot(state, server_id, id) else {
        return Ok("notHeld");
    };
    swap_allowed(home)?;
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    // The user removed the account from Ghostex here, so no chat runs on it.
    if !store::read(&db)?
        .accounts
        .iter()
        .any(|saved| saved.id == id)
    {
        return Ok("notHeld");
    }
    let Some(row) = row else {
        return Ok("notHeld");
    };
    if login(home, &row)? != Login::Token(held.token_sha256) {
        return Ok("notHeld");
    }
    let age = params
        .get("ageSeconds")
        .and_then(Value::as_f64)
        .filter(|age| age.is_finite() && *age >= 0.);
    let (Some(usage), Some(age)) = (params.get("usage").filter(|v| v.is_object()), age) else {
        return Err(DomainStateError::bad_request(
            "The usage reading arrived incomplete.",
        ));
    };
    usage_screen::import(
        home,
        &json!({ "email": row.email, "organizationUuid": row.organization }),
        usage.clone(),
        age,
        Some(USAGE_HOLD),
    )
    .map_err(DomainStateError::bad_request)?;
    // The next reader of the accounts shows it.
    state.accounts.invalidate();
    endpoint::meters_changed(state);
    Ok("taken")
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
