//! `/api/achievements`: `{}` reads where everything stands, `{"note": "<id>"}` counts what only an
//! app sees, and `{"card": "<action>", "step"?: "<id>"}` keeps what was done with the sidebar's
//! Getting started card. Every call answers with the same thing: the achievements and the card.

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::catalog::{find, ACHIEVEMENTS, GETTING_STARTED_ACTIONS};
use super::store::{self, CARD_FOLDED, CARD_REMOVED, CARD_SHOWN};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

pub(crate) const ACHIEVEMENTS_ENDPOINT: &str = "/api/achievements";

fn failed(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("Achievements could not be read: {error}"),
    }
}

pub(crate) fn handle_achievements_http(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let db = crate::storage::open_gxserver_database(paths).map_err(failed)?;
    let text = |key: &str| params.get(key).and_then(Value::as_str);
    if let Some(id) = text("note") {
        let entry = find(id)
            .filter(|entry| entry.from_app)
            .ok_or_else(|| DomainStateError::bad_request("No achievement an app can report."))?;
        store::note(&db, paths, entry.id).map_err(failed)?;
    }
    if let Some(action) = text("card") {
        let action = crate::telemetry::taxonomy::match_enum(GETTING_STARTED_ACTIONS, action)
            .ok_or_else(|| DomainStateError::bad_request("No such card action."))?;
        let step = text("step").and_then(find).map(|entry| entry.id);
        act(&db, action, step).map_err(failed)?;
    }
    answer(&db, paths).map_err(failed)
}

fn act(db: &Connection, action: &'static str, step: Option<&'static str>) -> rusqlite::Result<()> {
    match action {
        "folded" => store::set_state(db, CARD_FOLDED, "1")?,
        "unfolded" => store::set_state(db, CARD_FOLDED, "0")?,
        "removed" => store::set_state(db, CARD_REMOVED, "1")?,
        // The app says it at every start; it is news once.
        "shown" if store::state(db, CARD_SHOWN)?.is_some() => return Ok(()),
        "shown" => store::set_state(db, CARD_SHOWN, "1")?,
        _ => {}
    }
    crate::telemetry::getting_started(action, step, store::earned_ids(db).len());
    Ok(())
}

fn answer(db: &Connection, paths: &GxserverPaths) -> rusqlite::Result<Value> {
    let standings = store::count(db, paths)?;
    let achievements: Vec<Value> = ACHIEVEMENTS
        .iter()
        .map(|entry| {
            let standing = standings.get(entry.id).cloned().unwrap_or_default();
            json!({
                "id": entry.id,
                "needed": entry.needed,
                "progress": standing.progress.min(entry.needed),
                "earnedAt": standing.earned_at,
                "fromPast": standing.from_past,
            })
        })
        .collect();
    let is_set = |key: &str| store::state(db, key).map(|value| value.as_deref() == Some("1"));
    Ok(json!({
        "achievements": achievements,
        "card": { "folded": is_set(CARD_FOLDED)?, "removed": is_set(CARD_REMOVED)? },
    }))
}
