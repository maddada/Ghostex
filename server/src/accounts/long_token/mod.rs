//! A Claude account's one-year token on the user's computers without a screen: the user makes one
//! token on the computer the account is signed in on, ticks the computers that may use it, and
//! each of them saves it as that account's login in its own Claude Swap.
//!
//! CDXC:AgentProviders 2026-12-27 DECISION:
//! User picked this on the page "Claude setup token: what it can do for your accounts" (Q2916,
//! "everyone off by default" in Q2918): "In an account's Manage page you make one token and tick
//! which computers may use it. Boxes use the same one. Usage numbers keep coming from your main
//! computer."
//!
//! CDXC:Security 2026-12-27 WHY:
//! The token signs in as the user for a year, so it goes only from this gxserver to the other
//! one, over the link the desktop app keeps to it, in the request's body. An agent's session token
//! can't make, tick or end one (server/accounts_http.rs), the relay never forwards the endpoint
//! (connected_computers/relay.rs), it reaches Claude Swap on stdin, and no error, log line or
//! answer carries it.
//!
//! - `wizard.rs`: Settings' steps that do all accounts and computers at once.
//! - `send.rs`: the computer that made it. Tells the ticked and unticked computers, again until
//!   each has answered.
//! - `receive.rs`: `/api/accountTokenRemote`, the computer that uses it.
//! - `usage.rs`: the readings one computer hands to another.
//! - `about.rs`: what that computer says about them later.
//! - `held.rs`: the tokens it uses as an account's only login.
//! - `night_cover.rs`: the token takes over when a normal sign-in ends, on every computer, or
//!   takes its place before that where the user picked it (`night_cover/change_over.rs`).
//! - `kept.rs`: the normal sign-ins whose place it took, locked away for the way back.
//!
//! SEE-ALSO: cloud_boxes/agent_logins.rs (makes and seals the token, shared with cloud boxes),
//! cloud_boxes/long_token.rs (who may use it), packages/gx-protocol/src/long_token.rs.

mod about;
pub(crate) mod held;
mod kept;
pub(crate) mod night_cover;
mod receive;
mod send;
pub(crate) mod usage;
mod wizard;

use std::collections::BTreeMap;
use std::sync::Arc;

use ghostex_gx_protocol::long_token::{
    LongToken, LongTokenComputer, LongTokenComputerState, LongTokenCover, LongTokenState,
    LongTokensResult,
};
use ghostex_gx_protocol::year_sign_in::TokenUse;
use serde_json::{json, Map, Value};

use super::endpoint::required;
use super::model::{Provider, SavedAccount};
use super::store;
use crate::cloud_boxes::long_token::{self as tokens, ComputerState, TokenComputer, TokenView};
use crate::domain::DomainStateError;
use crate::server::AppState;

pub(crate) use receive::{handle, try_changing, ENDPOINT};

/// Every operation of `/api/agentAccounts` that belongs here starts with this.
pub(crate) const OPERATION_PREFIX: &str = "longToken";

/// Looks at once: a new token was made.
pub(crate) fn wake() {
    send::wake();
    night_cover::wake();
}

/// The account's `claude setup-token` run ended, whichever way.
pub(crate) fn settled(state: &AppState, account_id: &str) {
    wake();
    wizard::settled(state, account_id);
}

/// The one-year sign-in takes over for this account on this computer before anything else does
/// when its normal one ends.
pub(crate) fn steps_in(account_id: &str) -> bool {
    tokens::here(account_id).is_some_and(|here| here.uses.is_some())
}

/// Whether the account's sign-in ending here is nothing the user has to do anything about.
pub(crate) fn needs_no_sign_in(account_id: &str) -> bool {
    tokens::here(account_id)
        .and_then(|here| here.uses)
        .is_some_and(|uses| uses != TokenUse::Keep)
}

/// How the account is signed in on this computer now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KindHere {
    /// Normally, or signed out.
    SignIn,
    /// With a one-year token, which reads no usage by itself.
    OneYear,
}

pub(crate) fn kind_here(account_id: &str) -> KindHere {
    if night_cover::on(account_id).is_some() || night_cover::runs_on_sent(account_id) {
        KindHere::OneYear
    } else {
        KindHere::SignIn
    }
}

/// Loads what this computer holds, starts telling the other computers and looks after the accounts
/// whose sign-in ended.
pub(crate) fn start(state: Arc<AppState>) {
    let db = crate::storage::open_gxserver_database(&state.paths).ok();
    if let Some(db) = &db {
        held::load(db);
        kept::load(db);
    }
    tokens::load(&state.paths);
    usage::load(&state.paths, db.as_deref());
    super::live_usage::load_refusals(&state.paths, db.as_deref());
    night_cover::start(state.clone(), db.as_deref());
    send::start(state);
}

/// `longTokens`, `longTokenMake`, `longTokenPaste`, `longTokenCancel`, `longTokenComputer`,
/// `longTokenNightCover` and `longTokenEnd`: each answers every account's token. The wizard's
/// (wizard.rs) answer how all of it stands. Blocking.
pub(super) fn dispatch(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let operation = required(params, "operation")?;
    if operation.starts_with("longTokenWizard")
        || matches!(
            operation,
            "longTokenBack" | "longTokenLost" | "longTokenCheck"
        )
    {
        return wizard::dispatch(state, operation, params);
    }
    let accounts = claude_accounts(state)?;
    let account = || -> Result<&SavedAccount, DomainStateError> {
        let id = required(params, "id")?;
        accounts
            .iter()
            .find(|account| account.id == id)
            .ok_or_else(|| DomainStateError::not_found("Claude account not found."))
    };
    match operation {
        "longTokens" => {}
        "longTokenMake" => {
            tokens::make(&Arc::new(state.clone()), &account()?.id)?;
        }
        "longTokenPaste" => {
            let account = account()?;
            let made_on = params
                .get("madeOn")
                .and_then(Value::as_str)
                .filter(|day| !day.trim().is_empty());
            crate::cloud_boxes::pasted_token::save(
                &Arc::new(state.clone()),
                &account.id,
                account.identity.split_once(':').unwrap_or_default(),
                params
                    .get("token")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                made_on,
                params.get("boxes").and_then(Value::as_bool) == Some(true),
            )
            .map_err(DomainStateError::bad_request)?;
        }
        "longTokenCancel" => tokens::cancel(&account()?.id),
        "longTokenComputer" => {
            let server_id = required(params, "serverId")?;
            let allowed = params
                .get("allowed")
                .and_then(Value::as_bool)
                .ok_or_else(|| {
                    DomainStateError::bad_request("Choose whether this computer may use the token.")
                })?;
            // Unticking also works for an account that was removed here since.
            let id = if allowed {
                account()?.id.clone()
            } else {
                required(params, "id")?.to_string()
            };
            let known = tokens::views(&state.paths)
                .get(&id)
                .and_then(|view| view.computers.get(server_id))
                .map(|computer| computer.name.clone());
            let name = crate::connected_computers::list()
                .into_iter()
                .find(|computer| computer.server_id == server_id)
                .map(|computer| computer.name)
                .or(known);
            let Some(name) = name else {
                return Err(DomainStateError::not_found(
                    "This computer isn't connected. Open Ghostex on it, then try again.",
                ));
            };
            if allowed {
                make_sure(state, account()?)?;
            }
            tokens::allow(
                &state.paths,
                &id,
                server_id,
                &name,
                allowed.then_some(TokenUse::AtTheEnd),
            )
            .map_err(DomainStateError::bad_request)?;
            send::tell_now(state, &id, &[server_id.to_string()]);
        }
        "longTokenNightCover" => {
            let allowed = params
                .get("allowed")
                .and_then(Value::as_bool)
                .ok_or_else(|| {
                    DomainStateError::bad_request("Choose whether the token may take over.")
                })?;
            let id = &account()?.id;
            if allowed {
                make_sure(state, account()?)?;
            }
            let note = || tokens::allow_night_cover(&state.paths, id, allowed);
            if !allowed && night_cover::is_covered(id) {
                night_cover::end(state, id, note)?;
            } else {
                note().map_err(DomainStateError::bad_request)?;
            }
            if allowed {
                night_cover::lift_pause(state, id);
            }
            night_cover::wake();
        }
        "longTokenEnd" => {
            end(state, required(params, "id")?)?;
        }
        _ => {
            return Err(DomainStateError::bad_request("Unknown token operation."));
        }
    }
    // Making one can have added an account since; nothing here changes the list.
    serde_json::to_value(view(state, &accounts)).map_err(store::error)
}

/// A token made for boxes was never compared with the account. Before it becomes a login of the
/// user's computers, Claude says whose it is.
fn make_sure(state: &AppState, account: &SavedAccount) -> Result<(), DomainStateError> {
    let (_, organization) = account.identity.split_once(':').unwrap_or_default();
    crate::cloud_boxes::pasted_token::make_sure(state, &account.id, organization)
        .map_err(DomainStateError::bad_request)
}

/// Takes the account's token back from this computer, its boxes and every computer it was sent to.
fn end(state: &AppState, id: &str) -> Result<(), DomainStateError> {
    night_cover::end(state, id, || tokens::end(&state.paths, id))?;
    let left: Vec<String> = tokens::views(&state.paths)
        .remove(id)
        .map(|view| view.computers.into_keys().collect())
        .unwrap_or_default();
    send::tell_now(state, id, &left);
    crate::cloud_boxes::logins_changed(state);
    Ok(())
}

fn claude_accounts(state: &AppState) -> Result<Vec<SavedAccount>, DomainStateError> {
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    Ok(store::read(&db)?
        .accounts
        .into_iter()
        .filter(|account| account.provider == Provider::Claude)
        .collect())
}

fn view(state: &AppState, accounts: &[SavedAccount]) -> LongTokensResult {
    let mut views = tokens::views(&state.paths);
    let connected: BTreeMap<String, (String, bool)> = crate::connected_computers::list()
        .into_iter()
        .map(|computer| {
            let reachable = send::reachable(&computer).is_ok();
            (computer.server_id, (computer.name, reachable))
        })
        .collect();
    let mut long_tokens: Vec<LongToken> = accounts
        .iter()
        .map(|account| {
            let view = views.remove(&account.id).unwrap_or_default();
            row(&account.id, account.display_name(), view, &connected)
        })
        .collect();
    // An account removed from Settings whose token computers still hold stays, so it can be ended.
    for (id, view) in views {
        if !view.computers.is_empty() {
            long_tokens.push(row(&id, "Removed account".to_string(), view, &connected));
        }
    }
    LongTokensResult { long_tokens }
}

fn row(
    account_id: &str,
    name: String,
    mut view: TokenView,
    connected: &BTreeMap<String, (String, bool)>,
) -> LongToken {
    tokens::add_run(&mut view, account_id);
    let now = chrono::Utc::now();
    let ends_at = view.ends_at.map(|at| at.to_rfc3339());
    let (state, detail) = if view.waiting {
        (LongTokenState::Waiting, None)
    } else if let Some(failed) = view.failed {
        (LongTokenState::Error, Some(failed))
    } else {
        match view.ends_at {
            None if !view.has_token => (LongTokenState::None, None),
            Some(at) if at <= now => (LongTokenState::Ended, None),
            _ => (LongTokenState::Ready, None),
        }
    };
    let mut computers: Vec<LongTokenComputer> = view
        .computers
        .iter()
        .map(|(server_id, computer)| {
            let live = connected.get(server_id);
            computer_row(
                server_id,
                live.map(|(name, _)| name.as_str()),
                live.is_some_and(|(_, reachable)| *reachable),
                computer,
            )
        })
        .collect();
    for (server_id, (name, reachable)) in connected {
        if !view.computers.contains_key(server_id) {
            computers.push(LongTokenComputer {
                server_id: server_id.clone(),
                name: name.clone(),
                connected: *reachable,
                ..LongTokenComputer::default()
            });
        }
    }
    computers.sort_by_key(|computer| computer.name.to_lowercase());
    LongToken {
        account_id: account_id.to_string(),
        name,
        state,
        auth_url: view.auth_url,
        detail,
        made_at: view.made_at,
        added_at: view.added_at,
        ends_soon: super::sign_in_ends::token_soon(view.ends_at),
        ends_at,
        from: view.from.map(|from| from.name),
        boxes: view.boxes,
        night_cover: view.night_cover,
        cover: night_cover::on(account_id).map(|on| LongTokenCover {
            since: on.since,
            sign_in_ended_at: on.sign_in_ended_at,
        }),
        computers,
    }
}

fn computer_row(
    server_id: &str,
    live_name: Option<&str>,
    connected: bool,
    computer: &TokenComputer,
) -> LongTokenComputer {
    let name = live_name.unwrap_or(&computer.name).to_string();
    let own = computer.detail.clone();
    let (state, detail) = if !computer.allowed {
        let detail = own.unwrap_or_else(|| {
            if connected {
                format!("Removing it from {name}.")
            } else {
                format!("Removed when {name} connects.")
            }
        });
        (LongTokenComputerState::Removing, Some(detail))
    } else {
        match computer.state {
            ComputerState::Ready => (
                LongTokenComputerState::Ready,
                Some("Chats there run on this account without a sign-in.".to_string()),
            ),
            ComputerState::Changing => (
                LongTokenComputerState::SignedInThere,
                Some("Signed in there. This one takes over when its chats are idle.".to_string()),
            ),
            ComputerState::StandsBy => (
                LongTokenComputerState::SignedInThere,
                Some("Signed in there. This one takes over when that sign-in ends.".to_string()),
            ),
            ComputerState::SignedInThere => (LongTokenComputerState::Older, own),
            ComputerState::Refused => (
                LongTokenComputerState::Error,
                Some("Claude no longer accepts it there. Make a new one.".to_string()),
            ),
            ComputerState::Older => (LongTokenComputerState::Older, own),
            ComputerState::Error => (LongTokenComputerState::Error, own),
            ComputerState::Gone => (
                LongTokenComputerState::Error,
                Some(format!(
                    "{name} no longer has it. Untick and tick it to send it again."
                )),
            ),
            ComputerState::Waiting => (
                LongTokenComputerState::Waiting,
                Some(own.unwrap_or_else(|| {
                    if connected {
                        format!("Sending it to {name}.")
                    } else {
                        format!("Sent when {name} connects.")
                    }
                })),
            ),
        }
    };
    LongTokenComputer {
        server_id: server_id.to_string(),
        name,
        allowed: computer.allowed,
        connected,
        state,
        detail,
    }
}

/// What decides the card about one-year sign-ins in Settings > Accounts (`accounts/shape.rs`).
pub(super) fn card_facts(
    paths: &crate::paths::GxserverPaths,
    db: &rusqlite::Connection,
) -> Result<Value, DomainStateError> {
    wizard::card_facts(paths, db)
}

/// An account row's `oneYear`: the wizard's sign-in this computer has for the account, whether it is
/// in use yet or waits for the normal one to end.
pub(super) fn one_year_value(account_id: &str) -> Value {
    match tokens::here(account_id) {
        Some(here) if here.uses.is_some() => json!({
            "endsAt": here.ends_at.map(|at| at.to_rfc3339()),
            "endsSoon": super::sign_in_ends::token_soon(here.ends_at),
            "use": here.uses,
            "inUse": kind_here(account_id) == KindHere::OneYear,
        }),
        _ => Value::Null,
    }
}

/// An account row's `longToken`: that its login is a long-lasting token, the day it ends and the
/// computer it came from, when Ghostex put it here. `nightCover` while it stands in for a sign-in
/// that ended.
pub(super) fn row_value(account_id: &str, on_token: bool) -> Value {
    if let Some(on) = night_cover::on(account_id) {
        return json!({
            "endsAt": on.token_ends_at,
            "endsSoon": super::sign_in_ends::token_soon_text(on.token_ends_at.as_deref()),
            "from": tokens::here(account_id).and_then(|here| here.from).map(|from| from.name),
            "nightCover": { "since": on.since, "signInEndedAt": on.sign_in_ended_at },
        });
    }
    match held::find(account_id) {
        Some(held) => json!({
            "endsAt": held.ends_at,
            "endsSoon": super::sign_in_ends::token_soon_text(held.ends_at.as_deref()),
            "from": held.from_name,
        }),
        None if on_token => json!({ "endsAt": null, "endsSoon": false, "from": null }),
        None => Value::Null,
    }
}
