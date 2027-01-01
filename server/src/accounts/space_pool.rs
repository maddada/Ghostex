//! The accounts a Space's chats use (Ghostex Flow, `flow_lanes/space.rs`), as the pool every
//! automatic pick stays in, and what a person's own pick means there: it stays, also outside the
//! Space's accounts, and "once" stays until Ghostex next picks an account for the chat.
//! SEE-ALSO: space_hold.rs (a start that finds none of them usable), limit_wait.rs (the card).

use chrono::{DateTime, Utc};
use ghostex_gx_core::flow_lanes::FlowHeld;
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::codex_identity::codex_account_part;
use super::continuation::SwitchSource;
use super::endpoint::account_id;
use super::model::{Provider, Registry, SavedAccount, Snapshot};
use super::workspace_pool::{in_pool, Pool};
use crate::domain::DomainStateError;
use crate::flow_lanes::{space_of_new_session, space_of_session, ChatSpace};
use crate::paths::GxserverPaths;

/// The account a person picked for the chat, in its `runtimeSettings`: `{"id", "once"}`, empty
/// once Ghostex picked one. Written only while Flow is on.
pub(crate) const PICK_KEY: &str = "accountPick";

/// The accounts the Space of `session` ticked for `provider`; `None` when it ticked none.
pub(super) fn of_session(db: &Connection, session: &Value, provider: Provider) -> Option<Pool> {
    pool(db, space_of_session(db, session)?, provider)
}

/// [`of_session`] for a session about to be made in `project`: `runtime` is its settings so far,
/// `params` its create.
pub(crate) fn of_new_session(
    db: &Connection,
    project: &Value,
    runtime: &Map<String, Value>,
    params: &Map<String, Value>,
    provider: Provider,
) -> Option<Pool> {
    pool(
        db,
        space_of_new_session(db, project, runtime, params)?,
        provider,
    )
}

/// Refuses the account an agent named for a chat it makes when the chat's Space doesn't use it;
/// one the user named is never asked about.
pub(crate) fn refuse_outside(
    db: &Connection,
    project: &Value,
    runtime: &Map<String, Value>,
    params: &Map<String, Value>,
    id: &str,
) -> Result<(), DomainStateError> {
    let registry = super::store::read(db)?;
    let Some(account) = registry.accounts.iter().find(|a| a.id == id) else {
        return Ok(());
    };
    let pool = of_new_session(db, project, runtime, params, account.provider);
    let Some(pool) = pool.filter(|pool| !in_pool(id, Some(pool))) else {
        return Ok(());
    };
    let space = pool.space.map(|space| space.name).unwrap_or_default();
    Err(DomainStateError::bad_request(format!(
        "Chats in {space} use only the accounts the user picked for it, and {} isn't one of them. Leave out --account, or pass --user-named when the user named this account.",
        super::launch::saved_account_label(account),
    )))
}

/// [`refuse_outside`] for moving `session` to the account `id`.
pub(super) fn refuse_move_outside(
    db: &Connection,
    registry: &Registry,
    session: &Value,
    provider: Provider,
    id: &str,
) -> Result<(), DomainStateError> {
    let pool = of_session(db, session, provider).filter(|pool| !in_pool(id, Some(pool)));
    let (Some(pool), Some(account)) = (pool, registry.accounts.iter().find(|a| a.id == id)) else {
        return Ok(());
    };
    let space = pool.space.map(|space| space.name).unwrap_or_default();
    Err(DomainStateError::bad_request(format!(
        "Chats in {space} use only the accounts the user picked for it, and {} isn't one of them. Pick one of those, or use `ghostex agents switch-account --user-named` when the user named this account.",
        super::launch::saved_account_label(account),
    )))
}

/// An account that isn't on this computer keeps its saved id, so the pool is never empty and
/// nothing is taken from outside it when none of the Space's accounts is here.
fn pool(db: &Connection, chat: ChatSpace, provider: Provider) -> Option<Pool> {
    let ticked: Vec<&FlowHeld> = chat
        .holds
        .accounts
        .iter()
        .filter(|held| provider_of(held) == Some(provider))
        .collect();
    if ticked.is_empty() {
        return None;
    }
    let registry = super::store::read(db).unwrap_or_default();
    let mut away = Vec::new();
    let ids = ticked
        .into_iter()
        .map(|held| match here(&registry, held) {
            Some(account) => account.id.clone(),
            None => {
                away.push(held.name.clone());
                held.id.clone()
            }
        })
        .collect();
    Some(Pool {
        ids,
        space: Some(chat.space),
        away,
    })
}

fn provider_of(held: &FlowHeld) -> Option<Provider> {
    match held.id.split_once('-')?.0 {
        "claude" => Some(Provider::Claude),
        "codex" => Some(Provider::Codex),
        _ => None,
    }
}

/// The saved login a Space's account is on this computer. A Codex login read by an older
/// codex-swap is known by its workspace alone (codex_identity.rs), here or where it was ticked, and
/// the other computer's row of it is saved here too, without a login: the one signed in here wins.
fn here<'a>(registry: &'a Registry, held: &FlowHeld) -> Option<&'a SavedAccount> {
    let known = |account: &&SavedAccount| {
        account.id == held.id
            || held.also.as_deref() == Some(account.id.as_str())
            || workspace_id(account).as_deref() == Some(held.id.as_str())
    };
    let rows = || registry.accounts.iter().filter(known);
    let signed_in = || rows().filter(|account| !account.selector.is_empty());
    let same = |account: &&SavedAccount| account.id == held.id;
    signed_in()
        .find(same)
        .or_else(|| signed_in().next())
        .or_else(|| rows().find(same))
        .or_else(|| rows().next())
}

/// The id of a Codex login that names its member, as a reader that can't tell members apart has it.
fn workspace_id(account: &SavedAccount) -> Option<String> {
    let part = codex_account_part(&account.identity);
    (account.provider == Provider::Codex && part != account.identity)
        .then(|| format!("codex-{}", hex::encode(Sha256::digest(part.as_bytes()))))
}

/// The Claude and Codex accounts a Space's panel lists: the ones signed in here, and the ones
/// ticked for it on another computer.
pub(crate) fn rows_for_space(
    db: &Connection,
    ticked: &[FlowHeld],
) -> Result<Vec<Value>, DomainStateError> {
    let registry = super::store::read(db)?;
    let mut on: Vec<&str> = Vec::new();
    let mut away = Vec::new();
    for held in ticked {
        match here(&registry, held) {
            Some(account) if !account.selector.is_empty() => on.push(&account.id),
            account => away.push(json!({
                "id": held.id,
                "name": account.map_or_else(|| held.name.clone(), SavedAccount::display_name),
                "provider": provider_of(held).map(|provider| provider.id()),
                "on": true,
                "here": false,
            })),
        }
    }
    let mut accounts: Vec<&SavedAccount> = registry
        .accounts
        .iter()
        .filter(|account| !account.selector.is_empty())
        .collect();
    accounts.sort_by_key(|account| account.provider == Provider::Codex);
    let email = |account: &SavedAccount| {
        let email = account.identity.split(':').next().unwrap_or_default();
        email.contains('@').then(|| email.to_string())
    };
    let rows = accounts.into_iter().map(|account| {
        json!({
            "id": account.id,
            "also": workspace_id(account),
            "name": account.display_name(),
            "email": email(account),
            "provider": account.provider.id(),
            "on": on.contains(&account.id.as_str()),
            "here": true,
            "off": account.user_disabled,
            // Ghostex never picks it by itself, ticked or not.
            "manual": !account.eligible,
        })
    });
    Ok(rows.chain(away).collect())
}

/// Gives an account ticked for a Space what finds and names it on another computer: never its
/// email, which stays with the login.
pub(crate) fn describe_for_space(
    db: &Connection,
    held: &mut FlowHeld,
) -> Result<(), DomainStateError> {
    let registry = super::store::read(db)?;
    let account = here(&registry, held);
    if let Some(account) = account {
        held.id.clone_from(&account.id);
        held.name = account.display_name();
        held.also = workspace_id(account);
    }
    if held.name.contains('@') {
        held.name.clear();
    }
    Ok(())
}

/// Whether `pool` is a Space's and the last reading of `current`, the account its chat is on, says
/// that it is full until some time from now.
pub(super) fn is_used_up(
    pool: &Pool,
    snapshot: &Snapshot,
    current: Option<&str>,
    model: &str,
    now: DateTime<Utc>,
) -> bool {
    let resets_later = |at: &Option<String>| {
        at.as_deref()
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .is_some_and(|at| at > now)
    };
    pool.space.is_some()
        && snapshot.accounts.iter().any(|account| {
            Some(account_id(account).as_str()) == current
                && account.limits().any(|window| {
                    window.used_percent >= 100.
                        && super::recovery::relevant(window, model)
                        && resets_later(&window.resets_at)
                })
        })
}

/// What the limit card says of a Space that ran out, on top of its other facts
/// (`limit_wait::describe_in_pool`): which Space, its accounts that aren't on this computer, and
/// the accounts outside it that have room for the chat's `model`, to use when the user says so.
pub(super) fn add_card_facts(
    wait: &mut Value,
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: Option<&str>,
    model: &str,
    pool: &Pool,
) {
    let Some(space) = &pool.space else {
        return;
    };
    wait["space"] = json!({ "id": space.id, "name": space.name });
    if !pool.away.is_empty() {
        wait["away"] = json!(pool.away);
    }
    let has_room = |id: &str| {
        snapshot
            .accounts
            .iter()
            .any(|d| account_id(d) == id && super::recovery::trusted_room(d, model))
    };
    let others: Vec<Value> = registry
        .accounts
        .iter()
        .filter(|a| {
            a.provider == provider
                && Some(a.id.as_str()) != current
                && !in_pool(&a.id, Some(pool))
                && a.can_be_picked()
                && has_room(&a.id)
        })
        .map(|a| {
            let mut other = json!({ "account": a.display_name(), "accountId": a.id });
            // Its chats never leave it, so it can't be used just once.
            if a.keeps_its_sessions() {
                other["stays"] = json!(true);
            }
            other
        })
        .collect();
    wait["others"] = json!(others);
}

/// Whether a person's pick keeps `session` on the account it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    /// Ghostex picked it.
    None,
    /// A person did, until Ghostex next picks one.
    Once,
    Stays,
}

pub(super) fn pick_of(session: &Value) -> Pick {
    let runtime = &session["runtimeSettings"];
    let current = &runtime["accountId"];
    if let Some(pick) = runtime[PICK_KEY].as_object() {
        return match (pick.get("id") == Some(current), pick.contains_key("once")) {
            (true, true) => Pick::Once,
            (true, false) => Pick::Stays,
            (false, _) => Pick::None,
        };
    }
    // One made while Flow was off.
    let switch = &runtime["accountSwitch"];
    match switch["source"] == "manual" && switch["toAccountId"] == *current {
        true => Pick::Stays,
        false => Pick::None,
    }
}

/// Whether `session` is on an account outside its Space only for now.
pub(super) fn borrows(db: &Connection, session: &Value, provider: Provider) -> bool {
    pick_of(session) == Pick::Once
        && of_session(db, session, provider).is_some_and(|pool| {
            let current = session["runtimeSettings"]["accountId"].as_str();
            current.is_some_and(|id| !in_pool(id, Some(&pool)))
        })
}

/// Notes on `runtime` who picked the account it has now.
pub(super) fn note_switch(
    paths: &GxserverPaths,
    runtime: &mut Map<String, Value>,
    source: SwitchSource,
) {
    if !crate::flow_lanes::flow_on(paths) {
        runtime.remove(PICK_KEY);
        return;
    }
    match source {
        SwitchSource::Manual | SwitchSource::Forced if !super::autopilot::switching() => {
            note_pick(runtime, false)
        }
        SwitchSource::Once { .. } => note_pick(runtime, true),
        _ => {
            runtime.insert(PICK_KEY.into(), json!({}));
        }
    }
}

/// Notes on `runtime` that a person picked its account.
pub(crate) fn note_pick(runtime: &mut Map<String, Value>, once: bool) {
    let mut pick = json!({ "id": runtime.get("accountId").cloned().unwrap_or_default() });
    if once {
        pick["once"] = json!(true);
    }
    runtime.insert(PICK_KEY.into(), pick);
}
