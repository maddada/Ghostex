//! "Sign in to Claude once a year" (Settings › Accounts): the user picks accounts and computers
//! once, approves account after account in the browser, and every picked computer gets the one-year
//! sign-ins (tokens) by itself.
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User: "ok let's do 1 year sign in, implement the wizard :) I'll keep logins on macbook 16 so i
//! get usages since this machine i'm always working headed on so it's easy to relogin" and "offer
//! the wizard even if 1 account cuz it's easy u know". So one computer can go on with normal
//! sign-ins (`keep`). On the others the one-year one takes their place, and the normal one is
//! locked away there for the way back (night_cover/change_over.rs).
//!
//! What was picked is kept (`Plan`), so stopping halfway, a restart of gxserver or closing Settings
//! loses nothing. Approvals only ever start from a button: after a restart nothing opens a page by
//! itself.
//!
//! SEE-ALSO: cloud_boxes/agent_logins.rs (makes and checks a token), send.rs (tells the computers),
//! packages/gx-protocol/src/year_sign_in.rs (the answer),
//! apps/desktop/src/app/window/settings_modal/tabs/accounts/year_sign_in.rs (the screens).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use chrono::Utc;
use ghostex_gx_protocol::year_sign_in::{
    TokenUse, YearAccount, YearAccountState, YearCheck, YearComputer, YearOther, YearReach,
    YearSignInResult, YearUse, YearUseState,
};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{about, held, kept, night_cover, send};
use crate::accounts::{endpoint::required, model::*, store};
use crate::cloud_boxes::long_token::{
    self as tokens, Asks, ComputerState, Making, TokenComputer, TokenView,
};
use crate::connected_computers;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;

const KEY: &str = "accounts.yearSignIn.v1";
const KEEP_NONE: &str = "none";
/// A computer that was last connected longer ago than this isn't offered.
const KNOWN_FOR_MS: i64 = 45 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Turn {
    #[default]
    Next,
    Done,
    Skipped,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Account {
    id: String,
    turn: Turn,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Computer {
    server_id: String,
    name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Plan {
    /// The user hid the offer.
    hidden: bool,
    /// Every picked computer, this one included. `None` until the user picked once.
    computers: Option<Vec<Computer>>,
    /// Where the user goes on signing in: [`KEEP_NONE`] or a server id.
    keep: String,
    round: Vec<Account>,
}

impl Plan {
    fn next(&self) -> Option<String> {
        let next = self.round.iter().find(|one| one.turn == Turn::Next)?;
        Some(next.id.clone())
    }

    fn set(&mut self, id: &str, turn: Turn) {
        match self.round.iter_mut().find(|one| one.id == id) {
            Some(one) => one.turn = turn,
            // Approved by mistake instead of another, and used for this one.
            None => self.round.insert(
                0,
                Account {
                    id: id.to_string(),
                    turn,
                },
            ),
        }
    }

    fn uses(&self, server_id: &str) -> TokenUse {
        if self.keep == server_id {
            TokenUse::Keep
        } else {
            TokenUse::Now
        }
    }
}

/// What only this run of gxserver knows.
#[derive(Default)]
struct Running {
    /// Approvals follow one another until the user stops.
    on: bool,
    /// "A computer is lost or sold": whether Claude still takes each account's saved token.
    checks: HashMap<String, YearCheck>,
}

static RUNNING: LazyLock<Mutex<Running>> = LazyLock::new(Default::default);
/// One change of the plan at a time.
static CHANGING: Mutex<()> = Mutex::new(());

fn running() -> MutexGuard<'static, Running> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

fn changing() -> MutexGuard<'static, ()> {
    CHANGING.lock().unwrap_or_else(|e| e.into_inner())
}

fn read(db: &Connection) -> Result<Plan, DomainStateError> {
    let raw: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [KEY], |row| {
            row.get(0)
        })
        .optional()
        .map_err(store::error)?;
    Ok(raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

fn write(db: &Connection, plan: &Plan) -> Result<(), DomainStateError> {
    let raw = serde_json::to_string(plan).map_err(store::error)?;
    db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
        rusqlite::params![KEY, raw, Utc::now().to_rfc3339()],
    )
    .map_err(store::error)?;
    Ok(())
}

fn strings(params: &Map<String, Value>, key: &str) -> Vec<String> {
    params
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The wizard's operations; every one answers how it all stands. Blocking.
pub(super) fn dispatch(
    state: &AppState,
    operation: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    match operation {
        "longTokenWizard" => about::ask_soon(state),
        "longTokenWizardStart" => start(state, &db, params)?,
        "longTokenWizardSkip" => {
            let _changing = changing();
            let mut plan = read(&db)?;
            if let Some(id) = plan.next() {
                tokens::cancel(&id);
                plan.set(&id, Turn::Skipped);
                write(&db, &plan)?;
            }
            go_on(state, &plan)?;
        }
        "longTokenWizardAgain" => {
            let _changing = changing();
            let plan = read(&db)?;
            if let Some(id) = plan.next() {
                tokens::cancel(&id);
            }
            running().on = true;
            go_on(state, &plan)?;
        }
        // "It was this account": for the one that was approved by mistake, or the one asked for.
        "longTokenWizardUse" => {
            let _changing = changing();
            let id = required(params, "id")?;
            let mut plan = read(&db)?;
            let asked_for = plan.next().ok_or_else(|| {
                DomainStateError::bad_request("That approval is no longer open. Try again.")
            })?;
            tokens::use_for(&state.paths, &asked_for, id).map_err(DomainStateError::bad_request)?;
            plan.set(id, Turn::Done);
            write(&db, &plan)?;
            spread(state, &plan, id);
            go_on(state, &plan)?;
        }
        "longTokenWizardStop" => {
            let _changing = changing();
            running().on = false;
            if let Some(id) = read(&db)?.next() {
                tokens::cancel(&id);
            }
        }
        "longTokenWizardHide" => {
            let _changing = changing();
            let mut plan = read(&db)?;
            plan.hidden = true;
            write(&db, &plan)?;
        }
        "longTokenBack" => {
            for id in strings(params, "accounts") {
                super::end(state, &id)?;
            }
        }
        "longTokenLost" => {
            let _changing = changing();
            lost(state, &db, required(params, "serverId")?)?;
        }
        "longTokenCheck" => check(state)?,
        _ => return Err(DomainStateError::bad_request("Unknown sign-in operation.")),
    }
    serde_json::to_value(view(state, &db)?).map_err(store::error)
}

/// Keeps what was picked, gives every account that is approved already to the picked computers, and
/// starts with the first of `accounts`, which are approved now, again if need be.
fn start(
    state: &AppState,
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let _changing = changing();
    let known = computers(state, &read(db)?);
    let picked: Vec<Computer> = strings(params, "computers")
        .into_iter()
        .filter_map(|id| {
            let computer = known.iter().find(|computer| computer.server_id == id)?;
            Some(Computer {
                server_id: id,
                name: computer.name.clone(),
            })
        })
        .collect();
    if picked.is_empty() {
        return Err(DomainStateError::bad_request("Pick at least one computer."));
    }
    let accounts = accounts(db)?;
    let views = tokens::views(&state.paths);
    let mut plan = read(db)?;
    if let Some(id) = plan.next() {
        tokens::cancel(&id);
    }
    plan.computers = Some(picked);
    plan.keep = params
        .get("keep")
        .and_then(Value::as_str)
        .unwrap_or(KEEP_NONE)
        .to_string();
    plan.round = strings(params, "accounts")
        .into_iter()
        .filter(|id| accounts.iter().any(|account| account.id == *id))
        .map(|id| Account {
            id,
            turn: Turn::Next,
        })
        .collect();
    write(db, &plan)?;
    for account in &accounts {
        let view = views.get(&account.id);
        if usable(&account.id, view) && view.is_some_and(|view| view.from.is_none()) {
            spread(state, &plan, &account.id);
        }
    }
    running().on = true;
    running().checks.clear();
    go_on(state, &plan)
}

/// CDXC:Security 2026-12-28 WHY:
/// Only a token that is known to be this account's (`sure`). One made for cloud boxes, or before
/// the wizard, was never compared with the account, and handing it to every computer could run the
/// account's chats there on somebody else's plan.
fn usable(id: &str, view: Option<&TokenView>) -> bool {
    view.is_some_and(|view| {
        view.has_token
            && view.sure
            && view.ends_at.is_none_or(|at| at > Utc::now())
            && !night_cover::refused(id, own_made_at(view))
    })
}

fn own_made_at(view: &TokenView) -> &str {
    view.added_at
        .as_deref()
        .or(view.made_at.as_deref())
        .unwrap_or_default()
}

/// Opens the page of the next account, or ends the round.
fn go_on(state: &AppState, plan: &Plan) -> Result<(), DomainStateError> {
    let next = plan.next().filter(|_| running().on);
    let Some(id) = next else {
        running().on = false;
        return Ok(());
    };
    let made = tokens::make(&Arc::new(state.clone()), &id);
    running().on = made.is_ok();
    made
}

/// The account's approval ended, whichever way: the next page opens when it is saved. Every other
/// end waits for the user's answer on the page.
pub(super) fn settled(state: &AppState, id: &str) {
    if tokens::making(id).is_some() {
        return;
    }
    let _changing = changing();
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let Ok(mut plan) = read(&db) else {
        return;
    };
    if plan.next().as_deref() != Some(id) {
        return;
    }
    plan.set(id, Turn::Done);
    if write(&db, &plan).is_err() {
        return;
    }
    spread(state, &plan, id);
    if let Err(error) = go_on(state, &plan) {
        eprintln!("Could not open the next account's page: {}", error.message);
    }
}

/// Gives the account's token to the picked computers and takes it from the others.
fn spread(state: &AppState, plan: &Plan, id: &str) {
    let picked = plan.computers.as_deref().unwrap_or_default();
    let own = state.metadata.server_id.as_str();
    let here = picked.iter().any(|computer| computer.server_id == own);
    let mut failed = Vec::new();
    if here {
        failed.extend(tokens::use_here(&state.paths, id, plan.uses(own)).err());
        night_cover::lift_pause(state, id);
    } else if tokens::here(id).is_some_and(|here| here.uses.is_some()) {
        let note = || tokens::allow_night_cover(&state.paths, id, false);
        failed.extend(
            night_cover::end(state, id, note)
                .err()
                .map(|error| error.message),
        );
    }
    let has: Vec<String> = tokens::views(&state.paths)
        .remove(id)
        .map(|view| view.computers.into_keys().collect())
        .unwrap_or_default();
    for server_id in &has {
        if !picked
            .iter()
            .any(|computer| computer.server_id == *server_id)
        {
            failed.extend(tokens::allow(&state.paths, id, server_id, "", None).err());
        }
    }
    for computer in picked.iter().filter(|computer| computer.server_id != own) {
        let uses = plan.uses(&computer.server_id);
        failed.extend(
            tokens::allow(
                &state.paths,
                id,
                &computer.server_id,
                &computer.name,
                Some(uses),
            )
            .err(),
        );
    }
    for why in failed {
        eprintln!("Could not note who uses a one-year sign-in: {why}");
    }
    super::wake();
    crate::cloud_boxes::logins_changed(state);
}

/// The computer is gone: nothing is sent there any more, and it is told to drop what it has if it
/// ever comes back.
fn lost(state: &AppState, db: &Connection, server_id: &str) -> Result<(), DomainStateError> {
    let mut plan = read(db)?;
    let mut picked = match plan.computers.take() {
        Some(picked) => picked,
        None => computers(state, &plan)
            .into_iter()
            .map(|computer| Computer {
                server_id: computer.server_id,
                name: computer.name,
            })
            .collect(),
    };
    picked.retain(|computer| computer.server_id != server_id);
    plan.computers = Some(picked);
    if plan.keep == server_id {
        plan.keep = KEEP_NONE.to_string();
    }
    write(db, &plan)?;
    for (id, view) in tokens::views(&state.paths) {
        if view.computers.contains_key(server_id) {
            tokens::allow(&state.paths, &id, server_id, "", None)
                .map_err(DomainStateError::bad_request)?;
        }
    }
    super::wake();
    Ok(())
}

/// Asks Claude about every account's saved token, so that the user knows the lost computer is out.
fn check(state: &AppState) -> Result<(), DomainStateError> {
    let ids: Vec<String> = tokens::views(&state.paths)
        .into_iter()
        .filter(|(_, view)| view.has_token)
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        {
            let mut running = running();
            if running.checks.get(&id) == Some(&YearCheck::Asking) {
                continue;
            }
            running.checks.insert(id.clone(), YearCheck::Asking);
        }
        let state = state.clone();
        std::thread::spawn(move || {
            let says = match crate::cloud_boxes::pasted_token::still_works(&state, &id) {
                Some(true) => YearCheck::Works,
                Some(false) => YearCheck::Stopped,
                None => YearCheck::Unknown,
            };
            running().checks.insert(id, says);
            crate::cloud_boxes::logins_changed(&state);
        });
    }
    Ok(())
}

fn accounts(db: &Connection) -> Result<Vec<SavedAccount>, DomainStateError> {
    Ok(store::read(db)?
        .accounts
        .into_iter()
        .filter(|account| account.provider == Provider::Claude && !account.user_disabled)
        .collect())
}

/// This computer first, then every other the user has connected lately, by name.
fn computers(state: &AppState, plan: &Plan) -> Vec<YearComputer> {
    let own = state.metadata.server_id.clone();
    let picked = |server_id: &str| match &plan.computers {
        Some(picked) => picked
            .iter()
            .any(|computer| computer.server_id == server_id),
        None => true,
    };
    let mut others: BTreeMap<String, YearComputer> = BTreeMap::new();
    let now = Utc::now().timestamp_millis();
    let lately = connected_computers::read_known_computers(&state.paths.app_state_dir)
        .into_iter()
        .filter(|(_, _, seen)| now - seen < KNOWN_FOR_MS)
        .map(|(server_id, name, _)| (server_id, name));
    let had = tokens::views(&state.paths)
        .into_values()
        .flat_map(|view| view.computers)
        .filter(|(_, computer)| computer.allowed)
        .map(|(server_id, computer)| (server_id, computer.name));
    for (server_id, name) in lately.chain(had) {
        others
            .entry(server_id.clone())
            .or_insert_with(|| YearComputer {
                chosen: picked(&server_id),
                server_id,
                name,
                ..YearComputer::default()
            });
    }
    for computer in connected_computers::list() {
        let (reach, detail) = match send::reachable(&computer) {
            Err(why) => (YearReach::NoAccess, Some(why)),
            Ok(()) if about::knows(&computer.server_id) == Some(about::Knows::No) => {
                (YearReach::Older, None)
            }
            Ok(()) => (YearReach::On, None),
        };
        others.insert(
            computer.server_id.clone(),
            YearComputer {
                chosen: picked(&computer.server_id),
                server_id: computer.server_id,
                name: computer.name,
                this: false,
                reach,
                detail,
            },
        );
    }
    others.remove(&own);
    let mut all = vec![YearComputer {
        chosen: picked(&own),
        server_id: own,
        name: connected_computers::this_computer_name(),
        this: true,
        reach: YearReach::On,
        detail: None,
    }];
    let mut others: Vec<YearComputer> = others.into_values().collect();
    others.sort_by_key(|computer| computer.name.to_lowercase());
    all.extend(others);
    all
}

fn view(state: &AppState, db: &Connection) -> Result<YearSignInResult, DomainStateError> {
    let plan = read(db)?;
    let running = running();
    let mut views = tokens::views(&state.paths);
    let computers = computers(state, &plan);
    let accounts = accounts(db)?
        .iter()
        .map(|account| {
            let view = views.remove(&account.id).unwrap_or_default();
            let check = running.checks.get(&account.id).cloned();
            let stopped = check == Some(YearCheck::Stopped);
            let mut row = account_row(&account.id, &view, &plan, running.on, stopped);
            row.check = check;
            row.computers = computers
                .iter()
                .map(|computer| YearUse {
                    server_id: computer.server_id.clone(),
                    ..if computer.this {
                        own_use(&account.id)
                    } else {
                        other_use(view.computers.get(&computer.server_id))
                    }
                })
                .collect();
            row
        })
        .collect();
    Ok(YearSignInResult {
        hidden: plan.hidden,
        running: running.on,
        current: plan.next(),
        round: plan
            .round
            .iter()
            .filter(|one| one.turn != Turn::Skipped)
            .map(|one| one.id.clone())
            .collect(),
        keep: if plan.keep.is_empty() {
            state.metadata.server_id.clone()
        } else {
            plan.keep.clone()
        },
        accounts,
        computers,
    })
}

/// What decides the card above the Claude accounts, without whose they are. Unlike
/// `longTokenWizard` it doesn't have the other computers asked.
pub(super) fn card_facts(
    paths: &GxserverPaths,
    db: &Connection,
) -> Result<Value, DomainStateError> {
    let plan = read(db)?;
    let running = running();
    let mut views = tokens::views(paths);
    let states: Vec<YearAccountState> = accounts(db)?
        .iter()
        .map(|account| {
            let view = views.remove(&account.id).unwrap_or_default();
            let stopped = running.checks.get(&account.id) == Some(&YearCheck::Stopped);
            account_row(&account.id, &view, &plan, running.on, stopped).state
        })
        .collect();
    Ok(json!({
        "hidden": plan.hidden,
        "started": plan.next().is_some(),
        "states": states,
    }))
}

fn account_row(
    id: &str,
    view: &TokenView,
    plan: &Plan,
    running: bool,
    stopped: bool,
) -> YearAccount {
    let ends_at = view.ends_at.filter(|_| view.sure);
    let mut row = YearAccount {
        account_id: id.to_string(),
        ends_at: ends_at.map(|at| at.to_rfc3339()),
        ends_soon: crate::accounts::sign_in_ends::token_soon(ends_at),
        from: view.from.as_ref().map(|from| from.name.clone()),
        ..YearAccount::default()
    };
    let ready = usable(id, Some(view));
    row.state = match tokens::making(id) {
        Some(Making::Approving { auth_url }) => {
            row.auth_url = auth_url;
            YearAccountState::Approving
        }
        Some(Making::Checking) => YearAccountState::Checking,
        Some(Making::Asks(Asks::Another(account_id))) => {
            row.other = Some(YearOther { account_id });
            YearAccountState::WrongAccount
        }
        Some(Making::Asks(Asks::Unsure)) => YearAccountState::Confirm,
        Some(Making::Failed(why)) => {
            let refused = why == crate::cloud_boxes::pasted_token::NOT_ACCEPTED;
            row.detail = (!refused).then_some(why);
            YearAccountState::Failed
        }
        None if running
            && plan
                .round
                .iter()
                .any(|one| one.id == id && one.turn == Turn::Next) =>
        {
            YearAccountState::Next
        }
        // Deleted at Claude.
        None if ready && stopped => YearAccountState::Ended,
        None if ready => YearAccountState::Ready,
        None if view.has_token && view.sure => YearAccountState::Ended,
        // A Ghostex from before the wizard sent it, and only its fingerprint is kept.
        None => match held::find(id) {
            Some(held) => {
                row.ends_at = held.ends_at;
                row.from = Some(held.from_name);
                YearAccountState::Ready
            }
            None => YearAccountState::None,
        },
    };
    row
}

fn own_use(id: &str) -> YearUse {
    let state = if night_cover::still_has(id) {
        YearUseState::Removing
    } else if night_cover::on(id).is_some() || held::find(id).is_some() {
        YearUseState::OneYear
    } else if night_cover::changes_soon(id) {
        YearUseState::Changing
    } else if tokens::here(id).is_some_and(|here| here.uses.is_some()) {
        YearUseState::StandsBy
    } else {
        YearUseState::Off
    };
    YearUse {
        state,
        kept_until: kept::until(id).map(|at| at.to_rfc3339()),
        ..YearUse::default()
    }
}

fn other_use(computer: Option<&TokenComputer>) -> YearUse {
    let Some(computer) = computer else {
        return YearUse::default();
    };
    let state = match computer.state {
        _ if !computer.allowed => YearUseState::Removing,
        ComputerState::Ready => YearUseState::OneYear,
        ComputerState::Changing => YearUseState::Changing,
        ComputerState::StandsBy => YearUseState::StandsBy,
        ComputerState::Older | ComputerState::SignedInThere => YearUseState::Older,
        ComputerState::Error | ComputerState::Refused | ComputerState::Gone => YearUseState::Error,
        ComputerState::Waiting => YearUseState::Waiting,
    };
    let detail = match computer.state {
        ComputerState::Refused => {
            Some("Claude no longer accepts it there. Approve this account again.".to_string())
        }
        ComputerState::Gone => {
            Some("It was removed there. Approve this account again to send it.".to_string())
        }
        _ => computer.detail.clone(),
    };
    YearUse {
        server_id: String::new(),
        state,
        kept_until: computer.kept_until.clone(),
        detail,
    }
}
