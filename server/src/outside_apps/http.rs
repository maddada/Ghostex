//! `/api/outsideApps`: the owner's calls for the apps outside Ghostex.
//!
//! CDXC:OutsideApps 2026-12-30 DECISION:
//! No agent may connect an app, approve one or open the door. So everything that opens or gives more takes the desktop app's owner session or a paired phone, never the token file, which an agent's shell can read, and not even while this computer has no owner device yet. Closing (off, Remove, sign out, a lower level, fewer projects) takes every caller that may change settings.

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::oauth;
use super::service::{computers_json, now_ms, projects_json, said, For, NotOpened, Service, Way};
use super::sign_in::{Picked, Refused};
use super::store::{is_more_there, Closed, Closing, Level, Projects, There};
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

/// Whether the caller may give an app more: this computer's switch "Require Touch ID or your
/// password to approve" is off, or the caller says its user passed that check just now.
///
/// CDXC:OutsideApps 2026-12-30 WHY: the check itself is the approving device's, as for every plain approval (ai/security-tokens-and-approvals.md), so this can't prove it. It refuses a desktop or phone app that doesn't know the switch and would let the yes through without asking (security review).
/// SEE-ALSO: apps/desktop/src/app/connect_app_lifecycle.rs and the phone's src/settings/outsideApps.ts, which ask and send `confirmed`.
fn confirmed(service: &Service, params: &Value) -> Result<(), Not> {
    if flag(params, "confirmed")? == Some(true) {
        return Ok(());
    }
    match service.runtime.state() {
        Some(state) if crate::server::approvals_require_presence(&state) => Err(Not(
            StatusCode::FORBIDDEN,
            "presenceRequired",
            "This computer asks for Touch ID, Face ID or the password before a yes.".into(),
        )),
        _ => Ok(()),
    }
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

fn flag(params: &Value, name: &str) -> Result<Option<bool>, Not> {
    match &params[name] {
        Value::Null => Ok(None),
        Value::Bool(value) => Ok(Some(*value)),
        _ => Err(bad(format!("{name} is true or false."))),
    }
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

/// The same from another computer.
pub(super) fn read_projects(value: &Value) -> Option<Projects> {
    projects(value).ok()
}

/// What is picked on other computers: `[{id, projects}]`. One without projects is left out. `had`
/// keeps its name while it isn't connected.
fn computers(value: &Value, had: &[There]) -> Result<Vec<There>, Not> {
    let listed = match value {
        Value::Null => return Ok(Vec::new()),
        Value::Array(listed) if listed.len() <= super::elsewhere::COMPUTERS_MAX => listed,
        _ => return Err(bad("computers is a list of computers.")),
    };
    let mut picked: Vec<There> = Vec::new();
    for one in listed {
        let id = text(one, "id")?;
        let projects = projects(&one["projects"])?;
        if picked.iter().any(|there| there.server_id == id) {
            return Err(bad("A computer is listed twice."));
        }
        if projects == Projects::Only(Vec::new()) {
            continue;
        }
        let known = had.iter().find(|there| there.server_id == id);
        let connected = || Some(crate::connected_computers::find(id)?.name);
        let name = known.map(|there| there.name.clone()).or_else(connected);
        picked.push(There {
            server_id: id.to_string(),
            name: name.ok_or_else(|| failed("That computer isn't connected any more."))?,
            projects,
        });
    }
    Ok(picked)
}

fn way(params: &Value) -> Result<Option<Way>, Not> {
    match &params["way"] {
        Value::Null => Ok(None),
        way if way == "tunnel" => Ok(Some(Way::Tunnel)),
        way if way == "own" => {
            let address = oauth::own_address(text(params, "address")?).map_err(bad)?;
            Ok(Some(Way::Own(address)))
        }
        _ => Err(bad("way is \"tunnel\" or \"own\".")),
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
        "read" => {
            let mut answer = service.read();
            answer["projects"] = offered(service).await?;
            return Ok(answer);
        }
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
        // Asks them, so it takes a moment: the window opens without it.
        "computers" => {
            let offered = match service.runtime.state() {
                Some(state) => super::elsewhere::offered(&state).await,
                None => Vec::new(),
            };
            return Ok(json!({ "computers": offered }));
        }
        // Reads Tailscale, changes nothing: the user does every step there.
        "funnel" => {
            let port = service.own_port();
            return service
                .off_thread(move |_| super::funnel::read(port))
                .await
                .map_err(failed);
        }
        "stopVisitor" | "letVisitor" => return set_visitor(service, caller, params, op).await,
        _ => {}
    }
    if !may_open(caller) {
        return Err(owner_only());
    }
    let now = now_ms();
    let window = || text(params, "windowId");
    match op {
        "switchOn" => {
            if service
                .runtime
                .store
                .read(|apps| apps.apps().next().is_none())
            {
                return Err(failed("Connect an app first."));
            }
            confirmed(service, params)?;
            switch_on(service, params, For::Good).await?;
        }
        // Grok Bot on this computer; the window opens its website where that fails.
        "openApp" => {
            let opened = service.off_thread(|_| crate::grokbot::open_desktop_app());
            opened.await.and_then(|opened| opened).map_err(failed)?;
            return Ok(json!({}));
        }
        "newAddress" => {
            if service
                .runtime
                .store
                .read(|apps| apps.own_address.is_some())
            {
                return Err(failed(
                    "Apps come in by your own address. Change that one instead.",
                ));
            }
            service.new_address().await.map_err(not_opened)?;
            log(
                "outsideApps.on",
                "Other apps reach Ghostex at a new address".into(),
                None,
            );
        }
        "openWindow" => {
            way(params)?;
            let again: Vec<String> = service.runtime.store.read(|apps| {
                let back = apps.apps().filter(|app| !apps.on && app.enabled);
                back.map(|app| app.name.clone()).collect()
            });
            if !again.is_empty() {
                confirmed(service, params)?;
            }
            // First the window: a door nobody waits at closes again.
            let id = service.runtime.sign_ins(|all| all.open(now));
            if let Err(refused) = switch_on(service, params, For::Window).await {
                service.runtime.sign_ins(|all| all.close(&id));
                return Err(refused);
            }
            let mut answer = service.read();
            answer["projects"] = offered(service).await?;
            answer["windowId"] = json!(id);
            // It was off: these come in again too, and the window says so.
            answer["letsInAgain"] = json!(again);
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
                computers: computers(&params["computers"], &[])?,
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
                "computers": computers_json(&found.picked.computers),
            }));
        }
        "decide" => {
            let (id, code) = (window()?, text(params, "code")?);
            let yes = flag(params, "yes")?.ok_or_else(|| bad("yes is missing."))?;
            let found = service.runtime.sign_ins(|all| all.look(id, code, now));
            let found = found.map_err(refused)?;
            if yes {
                confirmed(service, params)?;
                has_room(service, &found.client_id)?;
            }
            // What is granted is what the window holds now, so that is what is logged.
            let decided = service.runtime.sign_ins(|all| {
                let found = all.look(id, code, now)?;
                all.decide(id, code, yes, now).map(|()| found)
            });
            let found = decided.map_err(refused)?;
            if yes {
                let picked = &found.picked;
                let may = said(picked.level, &picked.projects, &picked.computers);
                let summary = format!("Let the app \"{}\" in: it may {may}", found.name);
                log("outsideApps.connect", summary, Some(&found.return_host));
            }
        }
        _ => return Err(bad(format!("Unknown operation '{op}'."))),
    }
    Ok(service.read())
}

/// The projects an app can be given.
async fn offered(service: &Service) -> Result<Value, Not> {
    let offered = service.off_thread(|runtime| {
        let state = runtime.state();
        state.map_or(Ok(Vec::new()), |state| super::reach::offered(&state))
    });
    let offered = offered.await.and_then(|offered| offered);
    offered.map(Value::Array).map_err(failed)
}

fn not_opened(why: NotOpened) -> Not {
    match why {
        NotOpened::MovesApps(count) => {
            let apps = if count == 1 {
                "1 connected app uses".to_string()
            } else {
                format!("{count} connected apps use")
            };
            let message = format!("{apps} the address you have now. With another one, connect them again.");
            Not(StatusCode::CONFLICT, "movesApps", message)
        }
        NotOpened::Lost => Not(
            StatusCode::CONFLICT,
            "addressLost",
            "The tunnel's service no longer knows this computer's address. A new address works, but every app has to be connected again.".into(),
        ),
        NotOpened::Failed(reason) => failed(reason),
    }
}

async fn switch_on(service: &Service, params: &Value, asked: For) -> Result<(), Not> {
    let was = service.read()["url"].clone();
    let may_move = flag(params, "moveApps")? == Some(true);
    let opened = service.switch_on(way(params)?, asked, may_move).await;
    opened.map_err(not_opened)?;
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
        .ok_or_else(gone)
}

fn gone() -> Not {
    let message = "This app isn't connected any more.".to_string();
    Not(StatusCode::NOT_FOUND, "notFound", message)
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

/// Stops an app that comes over another computer, or lets it go on. Stopping takes every caller
/// that may change settings.
async fn set_visitor(service: &Service, caller: &Principal, params: &Value, op: &str) -> Answer {
    let (computer, app) = (text(params, "computerId")?, text(params, "appId")?);
    let known = service.runtime.store.read(|apps| {
        let mut all = apps.visitors();
        all.find(|one| one.server_id == computer && one.app_id == app)
            .cloned()
    });
    let known = known.ok_or_else(gone)?;
    let stop = op == "stopVisitor";
    if !stop {
        if !may_open(caller) {
            return Err(owner_only());
        }
        confirmed(service, params)?;
    }
    let closed = super::visits::stop(service, computer, app, stop).await;
    let closed = closed.map_err(|reason| failed(format!("Couldn't save it: {reason}")))?;
    let who = format!("The app \"{}\" from {}", known.name, known.computer);
    if stop {
        log(
            "outsideApps.narrow",
            format!("{who} is stopped here"),
            Some(app),
        );
    } else {
        log(
            "outsideApps.widen",
            format!("{who} may use this computer again"),
            Some(app),
        );
    }
    Ok(after(service, closed))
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
    // Only what the call names is written: another client may change the rest right now.
    let new_enabled = flag(params, "enabled")?;
    let new_level = match &params["level"] {
        Value::Null => None,
        _ => Some(level(params)?),
    };
    let new_projects = match &params["projects"] {
        Value::Null => None,
        value => Some(projects(value)?),
    };
    let enabled = new_enabled.unwrap_or(app.enabled);
    let level = new_level.unwrap_or(app.level);
    let projects = new_projects.clone().unwrap_or_else(|| app.projects.clone());
    let new_computers = match &params["computers"] {
        Value::Null => None,
        value => Some(computers(value, &app.computers)?),
    };
    let there = new_computers.as_ref().unwrap_or(&app.computers);
    let more = (enabled && !app.enabled)
        || level > app.level
        || projects.is_more_than(&app.projects)
        || is_more_there(&app.computers, there);
    if more && !may_open(caller) {
        return Err(owner_only());
    }
    if more {
        confirmed(service, params)?;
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
    if *there != app.computers {
        closings.push(Closing::OnlyThere(id.clone(), there.clone()));
    }
    let mut closed = Closed::Saved;
    for closing in closings {
        let one = service.close(closing).await;
        if one != Closed::Saved {
            closed = one;
        }
    }
    if more {
        let id = id.clone();
        let given = service
            .off_thread(move |runtime| {
                runtime.store.change(|apps| {
                    let Some(app) = apps.app_mut(&id) else {
                        return false;
                    };
                    if let Some(enabled) = new_enabled {
                        app.enabled = enabled;
                    }
                    if let Some(level) = new_level {
                        app.level = level;
                    }
                    if let Some(projects) = new_projects {
                        app.projects = projects;
                    }
                    if let Some(computers) = new_computers {
                        app.computers = computers;
                    }
                    true
                })
            })
            .await
            .and_then(|given| given);
        if !given.map_err(|reason| failed(format!("Couldn't save it: {reason}")))? {
            return Err(gone());
        }
        service.changed();
    }
    let now = service.runtime.store.read(|apps| apps.app(&id).cloned());
    let Some(now) = now else {
        return Err(gone());
    };
    let kind = if more {
        "outsideApps.widen"
    } else {
        "outsideApps.narrow"
    };
    let summary = if now.enabled {
        let may = said(now.level, &now.projects, &now.computers);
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
