//! `/api/outsideApps`: the owner's calls for the apps outside Ghostex.
//!
//! CDXC:OutsideApps 2026-12-30 DECISION:
//! No agent may connect an app, approve one or open the door. So everything that opens or gives more takes the desktop app's owner session or a paired phone, never the token file, which an agent's shell can read, and not even while this computer has no owner device yet. Closing (off, Remove, sign out, a lower level, fewer projects) takes every caller that may change settings.

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::oauth;
use super::service::{now_ms, projects_json, said, Service, Way};
use super::sign_in::{Picked, Refused};
use super::store::{Closed, Closing, Level, Projects};
use crate::audit::{self, Action, Actor, Outcome};
use crate::domain::read_domain_rpc_params;
use crate::protocol::{rpc_error, rpc_success};
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

pub(crate) const OUTSIDE_APPS_ENDPOINT: &str = "/api/outsideApps";

const PROJECTS_MAX: usize = 1_000;

/// Why a call did nothing: the code for the client and the sentence for the user.
struct Not(StatusCode, &'static str, String);

type Answer = Result<Value, Not>;

fn bad(message: impl Into<String>) -> Not {
    Not(StatusCode::BAD_REQUEST, "badRequest", message.into())
}

fn failed(message: impl Into<String>) -> Not {
    Not(StatusCode::BAD_REQUEST, "outsideAppsFailed", message.into())
}

fn owner_only() -> Not {
    Not(
        StatusCode::FORBIDDEN,
        "ownerOnly",
        "Open the Ghostex app on this computer, or pair a phone, first.".into(),
    )
}

/// The app's owner session or a paired phone.
fn may_open(caller: &Principal) -> bool {
    matches!(caller, Principal::Owner { .. } | Principal::Device { .. })
}

pub(crate) async fn handle_outside_apps_http(
    state: Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => Value::Object(params.clone()),
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match answer(&state.outside_apps, caller, &params).await {
        Ok(value) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Err(Not(status, code, message)) => routed_json(
            Some(endpoint_path),
            status,
            rpc_error(code, message, Some(request_id)),
        ),
    }
}

fn text<'a>(params: &'a Value, name: &str) -> Result<&'a str, Not> {
    params[name]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| bad(format!("{name} is missing.")))
}

fn level(params: &Value) -> Result<Level, Not> {
    Level::parse(text(params, "level")?).ok_or_else(|| bad("Unknown level."))
}

/// `"all"` or a list of project ids.
fn projects(value: &Value) -> Result<Projects, Not> {
    if value == "all" {
        return Ok(Projects::All);
    }
    let ids = value.as_array().filter(|ids| ids.len() <= PROJECTS_MAX);
    let ids: Option<Vec<String>> = ids.and_then(|ids| {
        ids.iter()
            .map(|id| Some(id.as_str()?.to_string()).filter(|id| !id.is_empty()))
            .collect()
    });
    ids.map(Projects::Only)
        .ok_or_else(|| bad("projects is \"all\" or a list of projects."))
}

fn way(params: &Value) -> Result<Option<Way>, Not> {
    match params["way"].as_str() {
        None => Ok(None),
        Some("tunnel") => Ok(Some(Way::Tunnel)),
        Some("own") => {
            let address = oauth::own_address(text(params, "address")?).map_err(bad)?;
            Ok(Some(Way::Own(address)))
        }
        Some(_) => Err(bad("way is \"tunnel\" or \"own\".")),
    }
}

fn refused(refused: Refused) -> Not {
    let (code, message) = match refused {
        Refused::Closed => (
            "windowClosed",
            "This took too long, or another window opened. Start again.".to_string(),
        ),
        Refused::Wrong { left: 0 } => (
            "windowClosed",
            "That was wrong too often. Start again.".to_string(),
        ),
        Refused::Wrong { left: 1 } => (
            "wrongCode",
            "That code isn't right. 1 try left.".to_string(),
        ),
        Refused::Wrong { left } => (
            "wrongCode",
            format!("That code isn't right. {left} tries left."),
        ),
        Refused::NothingPicked => ("nothingPicked", "Pick a project first.".to_string()),
    };
    Not(StatusCode::BAD_REQUEST, code, message)
}

fn log(kind: &str, summary: String, target: Option<&str>) {
    let action = Action::new(kind, summary).target(target.unwrap_or_default());
    audit::record(action, Actor::current(), Outcome::Done, None);
}

async fn answer(service: &Service, caller: &Principal, params: &Value) -> Answer {
    if !caller.is_owner_device() {
        return Err(Not(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Only you, from Ghostex on your computer or phone, can manage connected apps.".into(),
        ));
    }
    let op = params["op"].as_str().unwrap_or("read");
    match op {
        "read" => return Ok(service.read()),
        "off" => {
            let closed = service.switch_off().await;
            log(
                "outsideApps.off",
                "Other apps can't reach Ghostex any more".into(),
                None,
            );
            return Ok(after(service, closed));
        }
        "remove" | "signOut" => {
            let id = text(params, "appId")?.to_string();
            let name = name_of(service, &id)?;
            let (kind, summary, closing) = if op == "remove" {
                let summary = format!("Removed the app \"{name}\"");
                ("outsideApps.remove", summary, Closing::Remove(id.clone()))
            } else {
                let summary = format!("Signed the app \"{name}\" out");
                ("outsideApps.signOut", summary, Closing::SignOut(id.clone()))
            };
            let closed = service.close(closing).await;
            log(kind, summary, Some(&id));
            return Ok(after(service, closed));
        }
        "setApp" => return set_app(service, caller, params).await,
        _ => {}
    }
    if !may_open(caller) {
        return Err(owner_only());
    }
    let now = now_ms();
    let window = || text(params, "windowId");
    match op {
        "switchOn" => switch_on(service, way(params)?).await?,
        "newAddress" => {
            service.new_address().await.map_err(failed)?;
            log(
                "outsideApps.on",
                "Other apps reach Ghostex at a new address".into(),
                None,
            );
        }
        "openWindow" => {
            let way = way(params)?;
            // First the window: a door nobody waits at closes again.
            let id = service.runtime.sign_ins(|all| all.open(now));
            if let Err(refused) = switch_on(service, way).await {
                service.runtime.sign_ins(|all| all.close(&id));
                return Err(refused);
            }
            let mut answer = service.read();
            answer["windowId"] = json!(id);
            return Ok(answer);
        }
        "closeWindow" => {
            let id = window()?;
            service.runtime.sign_ins(|all| all.close(id));
        }
        "pick" => {
            let kind = params["kind"].as_str().map(str::to_string);
            if kind.as_deref().is_some_and(|id| !super::apps::is_kind(id)) {
                return Err(bad("Unknown app."));
            }
            let picked = Picked {
                kind,
                level: level(params)?,
                projects: projects(&params["projects"])?,
            };
            let id = window()?;
            let done = service.runtime.sign_ins(|all| all.pick(id, picked, now));
            done.map_err(refused)?;
            return Ok(json!({}));
        }
        "look" => {
            let (id, code) = (window()?, text(params, "code")?);
            let found = service.runtime.sign_ins(|all| all.look(id, code, now));
            let found = found.map_err(refused)?;
            has_room(service, &found.client_id)?;
            return Ok(json!({
                "name": found.name,
                "returnHost": found.return_host,
                "unusualHost": found.unusual_host,
                "kind": found.picked.kind,
                "level": found.picked.level.as_str(),
                "projects": projects_json(&found.picked.projects),
            }));
        }
        "decide" => {
            let (id, code) = (window()?, text(params, "code")?);
            let yes = params["yes"]
                .as_bool()
                .ok_or_else(|| bad("yes is missing."))?;
            let found = service.runtime.sign_ins(|all| all.look(id, code, now));
            let found = found.map_err(refused)?;
            if yes {
                has_room(service, &found.client_id)?;
            }
            // What is granted is what the window holds now, so that is what is logged.
            let decided = service.runtime.sign_ins(|all| {
                let found = all.look(id, code, now)?;
                all.decide(id, code, yes, now).map(|()| found)
            });
            let found = decided.map_err(refused)?;
            if yes {
                let may = said(found.picked.level, &found.picked.projects);
                let summary = format!("Let the app \"{}\" in: it may {may}", found.name);
                log("outsideApps.connect", summary, Some(&found.return_host));
            }
        }
        _ => return Err(bad(format!("Unknown operation '{op}'."))),
    }
    Ok(service.read())
}

async fn switch_on(service: &Service, way: Option<Way>) -> Result<(), Not> {
    let was = service.read()["url"].clone();
    service.switch_on(way).await.map_err(failed)?;
    let now = service.read()["url"].clone();
    if now != was {
        let at = now.as_str().unwrap_or_default();
        log(
            "outsideApps.on",
            format!("Other apps can reach Ghostex at {at}"),
            None,
        );
    }
    Ok(())
}

/// Said before the user approves, not by the app afterwards.
fn has_room(service: &Service, client_id: &str) -> Result<(), Not> {
    if service
        .runtime
        .store
        .read(|apps| apps.has_room_for(client_id))
    {
        return Ok(());
    }
    Err(failed(format!(
        "{} apps are connected, and that is the most. Remove one you don't use, then go on here.",
        super::store::APPS_MAX
    )))
}

fn name_of(service: &Service, id: &str) -> Result<String, Not> {
    service
        .runtime
        .store
        .read(|apps| {
            let own = apps.app(id).map(|app| app.name.clone());
            own.or_else(|| Some(apps.from_newer().find(|(known, _)| known == id)?.1))
        })
        .ok_or_else(|| {
            let gone = "This app isn't connected any more.".to_string();
            Not(StatusCode::NOT_FOUND, "notFound", gone)
        })
}

/// The new state, and a warning when what was closed is not on the disk.
fn after(service: &Service, closed: Closed) -> Value {
    let mut answer = service.read();
    if let Closed::NotSaved(reason) = closed {
        answer["notSaved"] = json!(format!(
            "It is closed now, but that couldn't be saved ({reason}). It would open again when Ghostex restarts. Free some space, then do it again."
        ));
    }
    answer
}

/// Switches an app on or off and sets its level and projects. What takes something away goes
/// first and always counts; the rest is only the owner's to give.
async fn set_app(service: &Service, caller: &Principal, params: &Value) -> Answer {
    let id = text(params, "appId")?.to_string();
    let name = name_of(service, &id)?;
    let app = service.runtime.store.read(|apps| apps.app(&id).cloned());
    let Some(app) = app else {
        return Err(failed(
            "A newer Ghostex connected this app. Update Ghostex to change it, or remove it.",
        ));
    };
    let enabled = params["enabled"].as_bool().unwrap_or(app.enabled);
    let level = match &params["level"] {
        Value::Null => app.level,
        _ => level(params)?,
    };
    let projects = match &params["projects"] {
        Value::Null => app.projects.clone(),
        value => projects(value)?,
    };
    let more_projects = match (&app.projects, &projects) {
        (Projects::All, _) => false,
        (Projects::Only(_), Projects::All) => true,
        (had, Projects::Only(ids)) => ids.iter().any(|id| !had.allows(id)),
    };
    let more = (enabled && !app.enabled) || level > app.level || more_projects;
    if more && !may_open(caller) {
        return Err(owner_only());
    }
    let mut closings = Vec::new();
    if !enabled && app.enabled {
        closings.push(Closing::AppOff(id.clone()));
    }
    if level < app.level {
        closings.push(Closing::LevelAtMost(id.clone(), level));
    }
    if let Projects::Only(ids) = &projects {
        if projects != app.projects {
            closings.push(Closing::OnlyProjects(id.clone(), ids.clone()));
        }
    }
    let mut closed = Closed::Saved;
    for closing in closings {
        let one = service.close(closing).await;
        if one != Closed::Saved {
            closed = one;
        }
    }
    let may = said(level, &projects);
    if more {
        let (id, projects) = (id.clone(), projects.clone());
        let given = service
            .off_thread(move |runtime| {
                runtime.store.change(|apps| {
                    if let Some(app) = apps.app_mut(&id) {
                        app.enabled = enabled;
                        app.level = level;
                        app.projects = projects;
                    }
                })
            })
            .await
            .and_then(|given| given);
        given.map_err(|reason| failed(format!("Couldn't save it: {reason}")))?;
        service.changed();
    }
    let kind = if more {
        "outsideApps.widen"
    } else {
        "outsideApps.narrow"
    };
    let summary = if enabled {
        format!("The app \"{name}\" may now {may}")
    } else {
        format!("The app \"{name}\" is switched off")
    };
    log(kind, summary, Some(&id));
    Ok(after(service, closed))
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
