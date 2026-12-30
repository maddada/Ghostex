//! The user's other computers, for an app that came in here: a call that names one of them goes to
//! its gxserver, which runs its own tools on it (`visits.rs`).
//!
//! Ids of another computer carry its server id in front (`S2:P1:G4`), so what an app got from one
//! computer leads back to it. An app reaches only the computers and projects the user picked for
//! it, and "all projects" never means another computer.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::look::text;
use super::reach::NO_CHAT;
use super::service::projects_json;
use super::store::{Level, OutsideApp, There};
use super::tools::still_in;
use super::visits::OUTSIDE_APP_CALL_ENDPOINT;
use crate::connected_computers::own_call;
use crate::server::AppState;

pub(super) const COMPUTERS_MAX: usize = 32;
/// Less than a call of an app may take (`tools::WITHIN`).
const TOOL_WITHIN: Duration = Duration::from_secs(40);
const PROJECTS_WITHIN: Duration = Duration::from_secs(8);
const NO_COMPUTER: &str = "No such computer. Use an id from list_computers.";

/// The arguments that name something of a computer, and how many parts such an id has there.
const NAMES: [(&str, usize); 3] = [("chat", 2), ("project", 1), ("message", 1)];

/// Which other computer a call is for, and its arguments as that computer reads them.
pub(super) fn target(
    here: &str,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<(Option<There>, Value), String> {
    let mut arguments = arguments.clone();
    let mut named: Option<String> = None;
    let mut name = |id: &str| match &named {
        Some(before) if before != id => Err("These ids are from different computers.".to_string()),
        _ => {
            named = Some(id.to_string());
            Ok(())
        }
    };
    if let Some(id) = text(&arguments, "computer") {
        name(id)?;
    }
    for (key, parts) in NAMES {
        let Some(id) = text(&arguments, key).map(str::to_string) else {
            continue;
        };
        if id.split(':').count() != parts + 1 {
            continue;
        }
        if let Some((computer, own)) = id.split_once(':') {
            name(computer)?;
            arguments[key] = json!(own);
        }
    }
    if let Some(arguments) = arguments.as_object_mut() {
        arguments.remove("computer");
    }
    let Some(named) = named.filter(|id| id != here) else {
        return Ok((None, arguments));
    };
    let there = app.computers.iter().find(|there| there.server_id == named);
    let there = there.cloned().ok_or(NO_COMPUTER)?;
    Ok((Some(there), arguments))
}

/// The app as the other computer hears of it with every call.
fn introduced(app: &OutsideApp, there: &There) -> Value {
    json!({
        "id": app.id,
        "name": app.name,
        "kind": app.kind,
        "level": app.level.as_str(),
        "projects": projects_json(&there.projects),
    })
}

/// The app `app_id` as it stands now for the computer `server_id`, which asks before it lets a
/// message in that waited there. `null` when it may do nothing there any more.
pub(super) fn still(state: &AppState, server_id: &str, app_id: &str) -> Value {
    let app = still_in(&state.outside_apps.runtime, app_id, Level::Look).ok();
    let app = app.and_then(|app| {
        let there = app
            .computers
            .iter()
            .find(|one| one.server_id == server_id)?;
        Some(introduced(&app, there))
    });
    json!({ "app": app })
}

/// Puts the computer in front of every id in its answer.
fn mark(value: &mut Value, computer: &str) {
    let marked = |id: &mut Value| {
        if let Value::String(own) = id {
            *own = format!("{computer}:{own}");
        }
    };
    match value {
        Value::Array(all) => all.iter_mut().for_each(|one| mark(one, computer)),
        Value::Object(fields) => {
            for (key, value) in fields.iter_mut() {
                match (key.as_str(), &mut *value) {
                    ("chat" | "message", Value::String(_)) => marked(value),
                    ("projects", Value::Array(projects)) => {
                        projects
                            .iter_mut()
                            .for_each(|project| marked(&mut project["id"]));
                    }
                    _ => mark(value, computer),
                }
            }
        }
        _ => {}
    }
}

/// Runs a tool on another computer.
pub(super) async fn run(
    state: &Arc<AppState>,
    app: &OutsideApp,
    there: There,
    needs: Level,
    name: &str,
    arguments: Value,
) -> Result<Value, String> {
    let params = json!({
        "op": "tool",
        "app": introduced(app, &there),
        "tool": name,
        "arguments": arguments,
    });
    let to = there.server_id.clone();
    let asked = move || own_call(&to, OUTSIDE_APP_CALL_ENDPOINT, params, TOOL_WITHIN);
    let answer = tokio::task::spawn_blocking(asked).await;
    let mut answer = answer
        .map_err(|_| "Try again.")?
        .map_err(|no| no.message())?;
    // The user may have taken it away while the other computer worked.
    let now = still_in(&state.outside_apps.runtime, &app.id, needs)?;
    let same = now
        .computers
        .iter()
        .find(|one| one.server_id == there.server_id);
    if same.is_none_or(|now| there.projects.is_more_than(&now.projects)) {
        return Err(NO_CHAT.into());
    }
    if let Some(no) = answer["no"].as_str() {
        return Err(no.to_string());
    }
    let mut said = answer["said"].take();
    mark(&mut said, &there.server_id);
    Ok(said)
}

pub(super) fn list_computers(state: &AppState, app: &OutsideApp) -> Value {
    let connected = crate::connected_computers::list();
    let mut computers = vec![json!({
        "id": state.metadata.server_id,
        "name": crate::connected_computers::this_computer_name(),
        "usual": true,
        "connected": true,
    })];
    computers.extend(app.computers.iter().map(|there| {
        let mut same = connected
            .iter()
            .filter(|one| one.server_id == there.server_id);
        let open = same.any(|one| one.agent_access && one.waiting.is_none());
        json!({ "id": there.server_id, "name": there.name, "connected": open })
    }));
    json!({ "computers": computers })
}

/// The connected computers an app can be given, each with its projects or why it has none now.
pub(super) async fn offered(state: &Arc<AppState>) -> Vec<Value> {
    let mut asked = tokio::task::JoinSet::new();
    let all = crate::connected_computers::list();
    let others = all
        .into_iter()
        .filter(|one| one.server_id != state.metadata.server_id);
    for (at, computer) in others.take(COMPUTERS_MAX).enumerate() {
        asked.spawn_blocking(move || {
            let mut said = json!({ "id": computer.server_id, "name": computer.name });
            let params = json!({ "op": "projects" });
            match own_call(
                &computer.server_id,
                OUTSIDE_APP_CALL_ENDPOINT,
                params,
                PROJECTS_WITHIN,
            ) {
                Ok(mut answer) => said["projects"] = answer["projects"].take(),
                Err(no) => said["why"] = json!(no.message()),
            }
            (at, said)
        });
    }
    let mut offered = Vec::new();
    while let Some(one) = asked.join_next().await {
        offered.extend(one.ok());
    }
    offered.sort_by_key(|(at, _)| *at);
    offered.into_iter().map(|(_, said)| said).collect()
}

#[cfg(test)]
#[path = "elsewhere_tests.rs"]
mod tests;
