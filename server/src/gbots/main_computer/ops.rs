//! `/api/gbots` ops for the main computer, on whichever computer the user asks from: `main` (what
//! the GBots space's pill and card show), `mainPick`, `mainPickLater`, `mainMove`, `mainMoveLater`,
//! `mainMoveCancel`, `mainMoveSeen`; and `create`, which makes a New GBot on the main computer.

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::super::endpoint::Asker;
use super::state;
use super::status::{self, MainComputer};

pub(crate) fn handles(op: &str) -> bool {
    matches!(
        op,
        "main"
            | "mainPick"
            | "mainPickLater"
            | "mainMove"
            | "mainMoveLater"
            | "mainMoveCancel"
            | "mainMoveSeen"
    )
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(crate) const REFUSAL: &str = "Only you pick the main computer and move GBots, from Ghostex on your computer or phone, or from a terminal outside Ghostex.";

/// All of them but `main`, which only reads.
pub(crate) fn is_users_step(op: &str) -> bool {
    handles(op) && op != "main"
}

fn forbidden() -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: REFUSAL.to_string(),
    }
}

fn away_message(main: &MainComputer) -> DomainStateError {
    DomainStateError {
        code: "computerNotConnected",
        message: format!(
            "{} is your main computer, where your GBots live, and it isn't connected now. Turn it on, or pick another main computer in Settings > Sync.",
            main.name
        ),
    }
}

/// The main computer when it is another, connected computer.
fn reach_main(
    main: &MainComputer,
) -> Result<crate::connected_computers::ConnectedComputer, DomainStateError> {
    crate::connected_computers::find(&main.server_id)
        .filter(|peer| peer.agent_access)
        .ok_or_else(|| away_message(main))
}

fn call_main(
    state: &AppState,
    main: &MainComputer,
    op: &str,
    extra: Value,
) -> Result<Value, DomainStateError> {
    let peer = reach_main(main)?;
    let mut call = json!({ "op": op });
    // This computer's copy of the pick, which made it ask `main` (CDXC:GBots 2026-12-11 in
    // settings_sync/group_view.rs).
    if let Some(pick) = crate::settings_sync::main_computer_pick(state) {
        call["pick"] = pick;
    }
    if let (Some(call), Some(extra)) = (call.as_object_mut(), extra.as_object()) {
        call.extend(extra.clone());
    }
    super::super::computer::call_computer(
        &peer,
        super::super::GBOTS_REMOTE_ENDPOINT,
        json!({ "main": call }),
    )
}

/// A New GBot asked for on a computer that isn't the main one: made on the main computer. `None`
/// when this is the main computer (or none is picked yet), so it is made here as before.
pub(crate) fn create_on_main(
    state: &AppState,
    asker: Asker,
    params: &Map<String, Value>,
) -> Result<Option<Value>, DomainStateError> {
    let Some(main) = status::main_computer(state).filter(|main| !main.this_computer) else {
        return Ok(None);
    };
    let asker = match asker {
        Asker::Chief => "chief",
        Asker::OwnerDevice => "owner",
        _ => "terminal",
    };
    let mut answer = call_main(
        state,
        &main,
        "create",
        json!({ "params": Value::Object(params.clone()), "asker": asker }),
    )?;
    answer["computer"] = json!({ "serverId": main.server_id, "name": main.name });
    status::refresh_soon();
    Ok(Some(answer))
}

/// The main computer's name and id when it is another computer; `null` otherwise.
pub(crate) fn main_elsewhere(state: &AppState) -> Value {
    match status::main_computer(state) {
        Some(main) if !main.this_computer => {
            json!({ "serverId": main.server_id, "name": main.name })
        }
        _ => Value::Null,
    }
}

/// The main computer was picked here, in Settings > Sync or in the sidebar's list.
pub(crate) fn picked(state: &AppState) {
    status::forget_group();
    status::refresh_soon();
    state::update(&state.paths, |main| main.pick_later = false);
}

pub(crate) fn run(
    state: &AppState,
    asker: Asker,
    op: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if is_users_step(op) && !asker.is_user() {
        return Err(forbidden());
    }
    let main = status::main_computer(state);
    match op {
        "mainPick" => {
            let server_id = text(params, "serverId").map(str::to_string);
            let seen = crate::settings_sync::Seen::of(params.get("seen"));
            if let Some(list) = crate::settings_sync::set_main_computer(state, server_id, &seen)? {
                return Ok(crate::settings_sync::look_again(list));
            }
            picked(state);
        }
        "mainPickLater" => state::update(&state.paths, |main| main.pick_later = true),
        "mainMove" => {
            let main = main
                .ok_or_else(|| DomainStateError::bad_request("Pick your main computer first."))?;
            let from = text(params, "from")
                .unwrap_or(&state.metadata.server_id)
                .to_string();
            let bots = params.get("bots").cloned().filter(Value::is_array);
            if main.this_computer {
                let bots = bots.and_then(|bots| serde_json::from_value(bots).ok());
                super::job::start(state, &from, None, bots)?;
            } else {
                let from_name = status::group(state)
                    .computers
                    .into_iter()
                    .find(|computer| computer.server_id == from)
                    .map(|computer| computer.name);
                call_main(
                    state,
                    &main,
                    "moveStart",
                    json!({ "from": from, "fromName": from_name, "bots": bots }),
                )?;
            }
            status::refresh_soon();
        }
        "mainMoveLater" => {
            let from = text(params, "from")
                .unwrap_or(&state.metadata.server_id)
                .to_string();
            let main_id = main.map(|main| main.server_id).unwrap_or_default();
            state::update(&state.paths, |state| {
                state.move_later.insert(from, main_id);
            });
        }
        "mainMoveCancel" | "mainMoveSeen" => {
            let peer_op = if op == "mainMoveCancel" {
                "moveCancel"
            } else {
                "moveSeen"
            };
            match main {
                Some(main) if !main.this_computer => {
                    call_main(state, &main, peer_op, json!({}))?;
                    status::refresh_soon();
                }
                _ if op == "mainMoveCancel" => super::job::cancel(state),
                _ => state::update(&state.paths, |main| main.done = None),
            }
        }
        _ => {}
    }
    Ok(view(state))
}

/// What the GBots space shows: the main computer, every computer and its GBots, the pick card
/// and the move card.
pub(crate) fn view(state: &AppState) -> Value {
    super::job::resume(state);
    let main = status::main_computer(state);
    let group = status::group(state);
    let peers = status::peers(state);
    let saved = state::read(&state.paths);
    let local = crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| super::super::record::list_bots(&db).ok())
        .unwrap_or_default();
    let connected = |server_id: &str| {
        crate::connected_computers::find(server_id).is_some_and(|peer| peer.agent_access)
    };
    let bots_on = |server_id: &str, this_computer: bool| -> Option<(usize, Vec<String>)> {
        if this_computer {
            return Some((
                local.len(),
                local.iter().map(|bot| bot.name.clone()).collect(),
            ));
        }
        peers
            .get(server_id)
            .map(|peer| (peer.bots, peer.names.clone()))
    };
    let computers: Vec<Value> = group
        .computers
        .iter()
        .map(|computer| {
            json!({
                "serverId": computer.server_id,
                "name": computer.name,
                "thisComputer": computer.this_computer,
                "connected": computer.this_computer || connected(&computer.server_id),
                "bots": bots_on(&computer.server_id, computer.this_computer).map(|(count, _)| count),
            })
        })
        .collect();
    // The move the main computer runs, and its last finished one.
    let (job, done) = match &main {
        Some(main) if main.this_computer => (
            saved.job.as_ref().map(|job| json!(job)),
            saved.done.as_ref().map(|job| json!(job)),
        ),
        Some(main) => {
            let peer = peers.get(&main.server_id);
            (
                peer.and_then(|peer| peer.job.clone()),
                peer.and_then(|peer| peer.done.clone()),
            )
        }
        None => (None, None),
    };
    let moving_from = job
        .as_ref()
        .and_then(|job| job["from"].as_str())
        .map(str::to_string);
    let away: Vec<Value> = match &main {
        Some(main) => group
            .computers
            .iter()
            .filter(|computer| computer.server_id != main.server_id)
            .filter(|computer| moving_from.as_deref() != Some(computer.server_id.as_str()))
            .filter(|computer| saved.move_later.get(&computer.server_id) != Some(&main.server_id))
            .filter_map(|computer| {
                let (count, names) = bots_on(&computer.server_id, computer.this_computer)?;
                (count > 0).then(|| {
                    json!({
                        "serverId": computer.server_id,
                        "name": computer.name,
                        "thisComputer": computer.this_computer,
                        "connected": computer.this_computer || connected(&computer.server_id),
                        "bots": count,
                        "names": names,
                    })
                })
            })
            .collect(),
        None => Vec::new(),
    };
    let needs_pick = main.is_none() && !saved.pick_later;
    let suggested = needs_pick
        .then(|| {
            group
                .computers
                .iter()
                .max_by_key(|computer| {
                    (
                        bots_on(&computer.server_id, computer.this_computer)
                            .map(|(count, _)| count)
                            .unwrap_or_default(),
                        computer.this_computer,
                    )
                })
                .map(|computer| computer.server_id.clone())
        })
        .flatten();
    json!({
        "main": main.as_ref().map(|main| json!({
            "serverId": main.server_id,
            "name": main.name,
            "thisComputer": main.this_computer,
            "implicit": main.implicit,
            "connected": main.this_computer || connected(&main.server_id),
        })),
        "computers": computers,
        "needsPick": needs_pick,
        "suggested": suggested,
        "away": away,
        "move": job,
        "done": done,
    })
}
