//! The usage of an account whose login here is a one-year token. Such a token may not read its own
//! usage, so a computer that can read it hands its reading over.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::receive::{held_slot, login, swap_allowed, text, Login};
use super::send::{call, reachable, Key};
use crate::accounts::{endpoint, endpoint::account_id, model::*, store, usage_screen};
use crate::cloud_boxes::long_token as tokens;
use crate::domain::DomainStateError;
use crate::server::AppState;

/// Claude Swap goes by a reading this long, so chats still see limits when one is late.
const USAGE_HOLD: Duration = Duration::from_secs(15 * 60);

/// Hands this computer's newest usage reading of each account to the computers on its token: a
/// token may not read usage itself.
pub(super) fn push(state: &AppState, computers: &[Key]) {
    if computers.is_empty() {
        return;
    }
    let snapshot = state.accounts.refresh(&state.paths.home_dir, false);
    for (id, server_id) in computers {
        let Some((usage, age)) = snapshot
            .accounts
            .iter()
            .find(|found| found.provider == Provider::Claude && account_id(found) == *id)
            .and_then(|found| reading(found, Utc::now()))
        else {
            continue;
        };
        let Some(computer) = crate::connected_computers::find(server_id)
            .filter(|computer| reachable(computer).is_ok())
        else {
            continue;
        };
        let params = json!({ "op": "usage", "accountId": id, "usage": usage, "ageSeconds": age });
        // A reading that didn't arrive is followed by the next one.
        if let Ok(answer) = call(&computer, params) {
            if answer["state"] == "notHeld" {
                let _ = tokens::note_gone(&state.paths, id, server_id);
                crate::cloud_boxes::logins_changed(state);
            }
        }
    }
}

/// The account's live reading in `cswap list`'s shape, and its age in seconds.
fn reading(account: &DiscoveredAccount, now: DateTime<Utc>) -> Option<(Value, f64)> {
    if account.status != "ready" || account.usage_error.is_some() || account.usage_stale {
        return None;
    }
    let read_at = DateTime::parse_from_rfc3339(account.usage_updated_at.as_deref()?).ok()?;
    let age = (now - read_at.with_timezone(&Utc)).num_milliseconds() as f64 / 1000.;
    let window =
        |window: &UsageWindow| json!({ "pct": window.used_percent, "resetsAt": window.resets_at });
    let mut usage = json!({});
    let mut scoped = Vec::new();
    for item in &account.usage {
        match (item.id.as_str(), &item.model) {
            (id @ ("fiveHour" | "sevenDay"), _) => usage[id] = window(item),
            (_, Some(model)) => {
                let mut row = window(item);
                row["name"] = json!(model);
                scoped.push(row);
            }
            // Extra usage is about paying, not room.
            _ => {}
        }
    }
    if !scoped.is_empty() {
        usage["scoped"] = json!(scoped);
    }
    (usage["fiveHour"].is_object() || usage["sevenDay"].is_object()).then_some((usage, age.max(0.)))
}

/// Gives Claude Swap here the reading another computer took of an account.
pub(super) fn take(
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
