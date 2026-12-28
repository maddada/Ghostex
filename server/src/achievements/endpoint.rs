//! `/api/achievements`: `{}` reads where everything stands, `{"note": "<id>"}` counts what only an
//! app sees, `{"takeNotice": true}` also hands out the badge to tell the user about now
//! (notices.rs), `{"picture": true}` also gives the picture of the full set (picture.rs), and
//! `{"card": "<action>", "step"?: "<id>"}` keeps what was done with the sidebar's Getting started
//! card. Every call answers with the same thing: the achievements and the card.

use std::collections::HashMap;

use base64::Engine as _;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::catalog::{find, ACHIEVEMENTS, CLIENT_GETTING_STARTED_ACTIONS, FULL_SET, FULL_SET_ID};
use super::store::{self, Standing, CARD_FOLDED, CARD_REMOVED, CARD_SHOWN};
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
        let action = crate::telemetry::taxonomy::match_enum(CLIENT_GETTING_STARTED_ACTIONS, action)
            .ok_or_else(|| DomainStateError::bad_request("No such card action."))?;
        let step = (action == "step_pressed")
            .then(|| {
                text("step")
                    .and_then(find)
                    .filter(|entry| entry.is_getting_started_step())
                    .map(|entry| entry.id)
            })
            .flatten();
        act(&db, action, step).map_err(failed)?;
    }
    let asks = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    let standings = store::count(&db, paths).map_err(failed)?;
    let mut answer = answer(&db, &standings).map_err(failed)?;
    if asks("takeNotice") {
        // One asking app gets it.
        let notice =
            store::exclusively(&db, paths, |db| super::notices::take(db, &store::read(db)?))
                .map_err(failed)?;
        answer["notice"] = json!(notice);
    }
    if asks("picture") {
        let earned_at = standings
            .get(FULL_SET_ID)
            .and_then(|standing| standing.earned_at.as_deref())
            .ok_or_else(|| DomainStateError::bad_request("Not all badges are earned yet."))?;
        let png = super::picture::png(earned_at).ok_or_else(|| failed("no picture"))?;
        answer["picture"] = json!(base64::engine::general_purpose::STANDARD.encode(png));
    }
    Ok(answer)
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
    let (steps_done, part) = store::getting_started_progress(db);
    crate::telemetry::getting_started(action, step, store::earned_ids(db).len(), steps_done, part);
    Ok(())
}

fn answer(db: &Connection, standings: &HashMap<String, Standing>) -> rusqlite::Result<Value> {
    let is_earned = |id: &str| {
        standings
            .get(id)
            .is_some_and(|standing| standing.earned_at.is_some())
    };
    let full = is_earned(FULL_SET_ID);
    let main_earned = ACHIEVEMENTS
        .iter()
        .filter(|entry| entry.is_main() && is_earned(entry.id))
        .count();
    let achievements: Vec<Value> = ACHIEVEMENTS
        .iter()
        .map(|entry| {
            let standing = standings.get(entry.id).cloned().unwrap_or_default();
            json!({
                "id": entry.id,
                "name": entry.name,
                "how": entry.how,
                "group": entry.group.name(),
                "main": entry.is_main(),
                "secret": entry.secret,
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
        "fullSet": {
            "earned": main_earned,
            "needed": FULL_SET,
            // Asked for a little early, so the answer is there with the last badge.
            "offer": main_earned as u32 + 3 >= FULL_SET && super::offer::is_open() && full,
        },
        // Nothing left to earn or tell: an app can stop asking.
        "settled": ACHIEVEMENTS.iter().all(|entry| is_earned(entry.id))
            && !super::notices::any_waiting(standings),
        "card": { "folded": is_set(CARD_FOLDED)?, "removed": is_set(CARD_REMOVED)? },
    }))
}
