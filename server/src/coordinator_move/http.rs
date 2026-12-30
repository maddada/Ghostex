//! `/api/coordinatorMove`: the steps of a move, asked for by the user's app on both computers.
//!
//! | `action` | where | |
//! | --- | --- | --- |
//! | `look`, `lookThere` | old, new | what the move would do (look.rs) |
//! | `pack`, `packAgain`, `renew`, `cancel` | old | stops the coordinator, answers all of it; still at it; let it go on |
//! | `receive`, `drop` | new | takes it in without opening it; never opens it |
//! | `handOver` | old | gives the key away: from here on it is the new computer's |
//! | `open` | new | opens it, with the key or with `forced` |
//! | `mail`, `deliver` | old, new | messages that came meanwhile |
//! | `close` | old | closes the row there |
//! | `takeBack` | old | the new one refused it, or `forced`: it goes on here |
//! | `told` | the copy that lost | the other one has these messages; false while there are more, else its row closes |
//! | `crewLook`, `crewThere` | old, new | which workers can follow, and why the others stay (crew.rs) |
//! | `crewAhead`, `crewAheadThere` | old, new | a worker's commits, while it still works |
//! | `crewPack` | old | stops a worker; then `receive` and the rest, as with a coordinator |
//! | `crewSeen`, `crewStays` | new | the app is still at it; a worker stays where it is |
//! | `list`, `overrule`, `follow` | any | what is unfinished; which of two copies goes on; whom a worker reports to |
//!
//! Each may be asked again with the same answer.

use std::sync::Arc;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::durable;
use super::ledger::{self, Lineage, Place};
use super::{
    afterwards, arriving, crew, crew_arriving, crew_leaving, internal, leaving, look, workers, Key,
    Result,
};
use crate::domain::{read_domain_rpc_params, DomainStateError};
use crate::joined_chat::switch;
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

pub(crate) const ENDPOINT: &str = "/api/coordinatorMove";

pub(crate) async fn handle(
    state: Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: Value,
) -> RoutedResponse {
    if !caller.is_users_own_caller() {
        let error = DomainStateError {
            code: "forbidden",
            message: "Only the user moves a coordinator, from its menu.".to_string(),
        };
        return domain_error_response(endpoint_path, request_id, error);
    }
    let params = match read_domain_rpc_params(&body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    drop(body);
    // Its own task, so an app that goes away never leaves a step half done.
    let done = tokio::spawn(async move { step(&state, params).await })
        .await
        .unwrap_or_else(|error| Err(internal(error)));
    match done {
        Ok(result) => routed_json(
            Some(endpoint_path),
            axum::http::StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// What was asked for.
struct Asked(Map<String, Value>);

impl Asked {
    fn text(&self, name: &str) -> Result<String> {
        let text = self.0.get(name).and_then(Value::as_str).unwrap_or_default();
        match text.trim() {
            "" => Err(DomainStateError::bad_request(format!(
                "Moving a coordinator needs {name}."
            ))),
            text => Ok(text.to_string()),
        }
    }

    fn yes(&self, name: &str) -> bool {
        self.0.get(name) == Some(&Value::Bool(true))
    }

    fn days(&self, name: &str) -> Option<u32> {
        self.0
            .get(name)
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| *value > 0)
    }

    fn take(&mut self, name: &str) -> Value {
        self.0.remove(name).unwrap_or_default()
    }

    fn key(&self) -> Result<Key> {
        Ok((self.text("projectId")?, self.text("sessionId")?))
    }

    fn place(&self, name: &str) -> Place {
        self.0.get(name).map(Place::of).unwrap_or_default()
    }

    fn texts(&self, name: &str) -> Vec<String> {
        let texts = self.0.get(name).and_then(Value::as_array);
        let texts = texts.into_iter().flatten().filter_map(Value::as_str);
        texts.map(str::to_string).collect()
    }
}

async fn step(state: &Arc<AppState>, params: Map<String, Value>) -> Result<Value> {
    let mut asked = Asked(params);
    let action = asked.text("action")?;
    match action.as_str() {
        "look" => look::here(state, asked.key()?).await,
        "pack" => {
            let names = (asked.text("fromName")?, asked.text("toName")?);
            leaving::pack(state, asked.key()?, names, asked.yes("stopWorking")).await
        }
        "crewLook" => match asked.yes("one") {
            true => crew_leaving::look(state, asked.key()?).await,
            false => {
                let all =
                    crew_leaving::look_at_all(state, asked.key()?, asked.days("days")).await?;
                Ok(json!({ "workers": all }))
            }
        },
        "crewPack" => {
            let names = (asked.text("fromName")?, asked.text("toName")?);
            crew_leaving::pack(state, asked.key()?, names, asked.texts("have")).await
        }
        "cancel" => leaving::end(state, &asked.text("moveId")?).await,
        "handOver" => {
            let (id, seal) = (asked.text("moveId")?, asked.text("seal")?);
            leaving::hand_over(state, id, asked.place("to"), seal).await
        }
        "open" => {
            let secret = match asked.yes("forced") {
                true => None,
                false => Some(asked.text("key")?),
            };
            arriving::open(state, asked.text("moveId")?, secret).await
        }
        "close" => {
            let (id, there) = (asked.text("moveId")?, asked.place("to"));
            let counts = asked.take("counts");
            leaving::close(state, id, there, counts, asked.texts("mail")).await
        }
        "mail" => {
            let id = asked.text("moveId")?;
            afterwards::stop(state, &id).await?;
            let worker = state.clone();
            switch::blocking(move || leaving::mail(&worker, &*switch::open(&worker)?, &id)).await
        }
        "told" => {
            let (id, mail) = (asked.text("moveId")?, asked.texts("mail"));
            Ok(json!({ "told": afterwards::finish(state, id, mail).await? }))
        }
        "takeBack" => leaving::take_back(state, asked.text("moveId")?, asked.yes("forced")).await,
        "overrule" => {
            let winner = Lineage {
                id: asked.text("winner")?,
                line: asked.texts("winnerLine"),
            };
            leaving::overrule(state, asked.key()?, winner, asked.place("to")).await
        }
        _ => {
            let worker = state.clone();
            switch::blocking(move || {
                let db = switch::open(&worker)?;
                at_once(&worker, &db, &action, &mut asked)
            })
            .await
        }
    }
}

/// The steps that are only reads and writes here.
fn at_once(state: &AppState, db: &Connection, action: &str, asked: &mut Asked) -> Result<Value> {
    let server_id = state.metadata.server_id.as_str();
    match action {
        "lookThere" => {
            let look = asked.take("look");
            let called = asked.text("toName").unwrap_or_default();
            look::there(state, db, &asked.text("projectId")?, &called, &look)
        }
        "receive" => {
            let pack = asked.take("pack");
            let chat = asked.text("sessionId").ok();
            let followers = match asked.take("followers") {
                Value::Null => Vec::new(),
                followers => serde_json::from_value(followers).map_err(internal)?,
            };
            let project_id = asked.text("projectId")?;
            arriving::receive(state, pack, &project_id, chat.as_deref(), followers)
        }
        "crewThere" => {
            let look = asked.take("look");
            let called = asked.text("toName").unwrap_or_default();
            crew_arriving::there(state, db, &asked.text("projectId")?, &called, &look)
        }
        "crewAhead" => crew_leaving::ahead(state, db, &asked.key()?, &asked.texts("have")),
        "crewAheadThere" => {
            let sent = asked.take("sent");
            crew_arriving::ahead(state, db, &asked.text("projectId")?, &sent)
        }
        "crewSeen" => {
            durable::write(db, |step| crew::seen(step, &asked.key()?))?;
            Ok(json!({ "seen": true }))
        }
        "crewStays" => {
            let worker = asked.place("worker");
            let its = (worker.project_id, worker.session_id);
            crew::stays(
                db,
                &asked.key()?,
                &worker.server_id,
                &its,
                &asked.text("why")?,
            )
        }
        "packAgain" => leaving::pack_again(state, db, &asked.text("moveId")?),
        "renew" => leaving::renew(db, &asked.text("moveId")?),
        "drop" => arriving::drop_it(state, db, &asked.text("moveId")?),
        "deliver" => {
            let message = asked.take("message");
            arriving::deliver(state, db, &asked.text("moveId")?, &message)
        }
        "follow" => {
            let (from, to) = (asked.text("from")?, asked.text("to")?);
            let follows = workers::follow(db, server_id, &asked.key()?, &from, &to)?;
            Ok(json!({ "follows": follows }))
        }
        "list" => list(db, server_id),
        _ => Err(DomainStateError::bad_request(
            "This Ghostex doesn't know that step.",
        )),
    }
}

/// The moves that aren't over, the workers that weren't told of one that is, and every copy of a coordinator here
/// that came to be by one: an app that is connected to two computers finds with it what was left
/// unfinished between them, and two copies that both go on.
fn list(db: &Connection, server_id: &str) -> Result<Value> {
    let now = super::now_ms();
    let mut unfinished = Vec::new();
    for row in ledger::open_moves(db)? {
        if row.is_over(now) {
            continue;
        }
        unfinished.push(json!({
            "moveId": row.id,
            "side": row.side,
            "state": row.state.name(),
            "projectId": row.key.0,
            "sessionId": row.key.1,
            "other": row.other.to_value(),
            "seal": row.seal,
            "counts": row.counts,
            "updatedAt": row.updated_at,
        }));
    }
    let mut copies = Vec::new();
    for key in ledger::copies(db)? {
        if !Lineage::is_live(db, &key)? {
            continue;
        }
        let copy = Lineage::here(db, server_id, &key)?;
        copies.push(json!({
            "id": copy.id,
            "line": copy.line,
            "projectId": key.0,
            "sessionId": key.1,
        }));
    }
    // Workers that follow a coordinator here and haven't come: the app goes on with them.
    let mut crews = Vec::new();
    for (key, crew) in crew::all(db)? {
        crews.push(json!({
            "projectId": key.0,
            "sessionId": key.1,
            "serverId": crew.server_id,
            "computer": crew.computer,
            "workers": crew.coming().collect::<Vec<_>>(),
        }));
    }
    let mut arrived = Vec::new();
    for row in ledger::arrived(db)? {
        // The ones on a third computer, which still name the coordinator as it was called before.
        let mut elsewhere = workers::read(db, server_id, &row.key, &Default::default())?;
        elsewhere.retain(|worker| {
            worker.is_open()
                && worker.server_id != server_id
                && worker.server_id != row.other.server_id
        });
        if elsewhere.is_empty() {
            continue;
        }
        arrived.push(json!({
            "projectId": row.key.0,
            "sessionId": row.key.1,
            "other": row.other.to_value(),
            "workers": elsewhere.iter().map(look::worker).collect::<Vec<_>>(),
        }));
    }
    Ok(json!({
        "serverId": server_id,
        "computer": crate::connected_computers::this_computer_name(),
        "unfinished": unfinished,
        "copies": copies,
        "arrived": arrived,
        "asleep": afterwards::waiting(db, server_id)?,
        "crews": crews,
    }))
}
