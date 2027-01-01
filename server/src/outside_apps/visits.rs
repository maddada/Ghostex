//! `/api/outsideAppCall`: another computer of the user passing on what an app asked there, and
//! asking for the projects here. Sent only by its gxserver, never relayed for an agent.
//!
//! This computer runs its own tools, with its own look at what the app reaches and at how each
//! chat asks, and its own question to the user. The other computer says which app it is and what
//! the user gave it there; with Agent access on it could do as much without any app. It is known by
//! the connection it came over, never by what the call says.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use super::oauth::clean_name;
use super::service::now_ms;
use super::store::{Closed, Closing, Level, OutsideApp, Tokens, Visitor};
use super::{elsewhere, tools};
use crate::connected_computers::{own_call, this_computer_name};
use crate::domain::read_domain_rpc_params;
use crate::protocol::{rpc_error, rpc_success};
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

pub(crate) const OUTSIDE_APP_CALL_ENDPOINT: &str = "/api/outsideAppCall";

/// Tools that stay on the computer they are on. SEE-ALSO: "Agent access" in ai/computer-mesh.md.
const NOT_ACROSS: [&str; 2] = ["stop_chat", "list_computers"];
/// The longest a call may wait for a chat here: a link between computers gives up after a minute.
const WAITS_AT_MOST: u64 = 25;
const ASK_WITHIN: Duration = Duration::from_secs(5);
const ID_MAX: usize = 80;

struct Known {
    app: OutsideApp,
    server_id: String,
    app_id: String,
    /// When the other computer last said what it may do.
    said_ms: i64,
}

/// The apps of other computers that asked for something since the start.
#[derive(Default)]
pub(super) struct Visits(Mutex<HashMap<String, Known>>);

/// Why a message of such an app doesn't go in now.
pub(super) enum NotNow {
    /// The other computer can't be asked.
    Unasked,
    Over(String),
}

fn key(server_id: &str, app_id: &str) -> String {
    format!("{server_id}/{app_id}")
}

fn stopped_here() -> String {
    format!("The user stopped this app on {}.", this_computer_name())
}

const NOT_ANY_MORE: &str = "The user doesn't let this app do that any more.";

impl Visits {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Known>> {
        self.0.lock().unwrap_or_else(|held| held.into_inner())
    }

    /// The app as the other computer last described it. `None` for an app of this computer.
    pub(super) fn app(&self, id: &str) -> Option<OutsideApp> {
        self.lock().get(id).map(|known| known.app.clone())
    }

    pub(super) fn forget(&self, server_id: &str, app_id: &str) {
        self.lock().remove(&key(server_id, app_id));
    }

    fn keep(&self, known: Known) {
        let old = now_ms() - 60 * 60 * 1000;
        let mut all = self.lock();
        all.retain(|_, one| one.said_ms > old);
        all.insert(known.app.id.clone(), known);
    }
}

/// The app a call names. What this version doesn't know is refused, not guessed.
fn read_app(server_id: &str, computer: &str, said: &Value) -> Option<Known> {
    let own_id = said["id"].as_str()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if own_id.is_empty() || own_id.len() > ID_MAX || !own_id.chars().all(plain) {
        return None;
    }
    let kind = said["kind"].as_str().filter(|id| super::apps::is_kind(id));
    // Its messages say both, so nobody takes them for those of an app that came in here.
    let name = clean_name(said["name"].as_str()?);
    let name = format!("{name} on {}", clean_name(computer));
    let app = OutsideApp {
        id: key(server_id, own_id),
        name,
        kind: kind.map(str::to_string),
        return_host: String::new(),
        client_id: String::new(),
        level: Level::parse(said["level"].as_str()?)?,
        projects: super::http::read_projects(&said["projects"])?,
        computers: Vec::new(),
        enabled: true,
        connected_at_ms: 0,
        last_used_at_ms: None,
        tokens: Tokens::default(),
        later: Map::new(),
    };
    Some(Known {
        app,
        server_id: server_id.to_string(),
        app_id: own_id.to_string(),
        said_ms: now_ms(),
    })
}

fn is_stopped(state: &AppState, server_id: &str, app_id: &str) -> bool {
    let store = &state.outside_apps.runtime.store;
    store.read(|apps| apps.is_stopped(server_id, app_id))
}

/// Before a message of such an app goes in: what it may do now, as its own computer says, no older
/// than `within_ms`. Nothing for an app of this computer. Blocking.
pub(super) fn ask_again(state: &AppState, id: &str, within_ms: i64) -> Result<(), NotNow> {
    let visits = &state.outside_apps.runtime.visits;
    let Some((server_id, app_id)) = id.split_once('/') else {
        return Ok(());
    };
    if is_stopped(state, server_id, app_id) {
        return Err(NotNow::Over(stopped_here()));
    }
    let said_ms = visits.lock().get(id).map(|known| known.said_ms);
    let said_ms = said_ms.ok_or_else(|| NotNow::Over(NOT_ANY_MORE.into()))?;
    let connected = crate::connected_computers::find(server_id);
    let shut = connected.is_some_and(|one| !one.agent_access);
    if !shut && now_ms() - said_ms <= within_ms {
        return Ok(());
    }
    let params = json!({ "op": "still", "appId": app_id });
    let said = own_call(server_id, OUTSIDE_APP_CALL_ENDPOINT, params, ASK_WITHIN);
    let said = said.map_err(|_| NotNow::Unasked)?;
    let computer = crate::connected_computers::find(server_id).map(|one| one.name);
    let known = read_app(server_id, &computer.unwrap_or_default(), &said["app"]);
    let Some(mut known) = known.filter(|known| known.app.id == id) else {
        visits.forget(server_id, app_id);
        return Err(NotNow::Over(NOT_ANY_MORE.into()));
    };
    let mut all = visits.lock();
    if let Some(before) = all.get(id) {
        // The computer's name as it was when the message came.
        known.app.name = before.app.name.clone();
    }
    all.insert(id.to_string(), known);
    Ok(())
}

/// Runs what an app of another computer asked for.
#[crate::one_copy]
async fn tool(
    state: &Arc<AppState>,
    server_id: &str,
    computer: &str,
    params: &Value,
) -> Result<Value, String> {
    let name = params["tool"].as_str().unwrap_or_default();
    let needs = tools::level_of(name).ok_or("This Ghostex doesn't know that yet.")?;
    if NOT_ACROSS.contains(&name) {
        return Err("This works only on the computer the app is connected to.".into());
    }
    let known = read_app(server_id, computer, &params["app"]);
    let known = known.ok_or("This Ghostex doesn't know that yet.")?;
    if is_stopped(state, server_id, &known.app_id) {
        return Err(stopped_here());
    }
    if needs > known.app.level {
        return Err(NOT_ANY_MORE.into());
    }
    let mut arguments = params["arguments"].clone();
    if name == "wait_for_chat" {
        let asked = arguments["seconds"].as_u64().unwrap_or(WAITS_AT_MOST);
        arguments = match arguments {
            Value::Object(mut given) => {
                given.insert("seconds".into(), json!(asked.min(WAITS_AT_MOST)));
                Value::Object(given)
            }
            _ => json!({}),
        };
    }
    let (id, runtime) = (known.app.id.clone(), &state.outside_apps.runtime);
    let shown = clean_name(params["app"]["name"].as_str().unwrap_or_default());
    let visitor = Visitor {
        server_id: server_id.to_string(),
        computer: clean_name(computer),
        app_id: known.app_id.clone(),
        name: shown,
        kind: known.app.kind.clone(),
        level: known.app.level,
        stopped: false,
        last_used_at_ms: now_ms(),
    };
    note(&known.app.name, name, &arguments);
    runtime.visits.keep(known);
    remember(state, visitor).await;
    tools::run(runtime, &id, name, &arguments).await
}

/// Every call, in this computer's own record.
fn note(app: &str, tool: &str, arguments: &Value) {
    use crate::audit::{record, Action, Actor, Outcome};
    let what = tools::title_of(tool).unwrap_or_default();
    let summary = format!("The app \"{app}\" used this computer: {what}");
    let target = arguments["chat"].as_str().or(arguments["project"].as_str());
    let target: String = target.unwrap_or_default().chars().take(ID_MAX).collect();
    let action = Action::new("outsideApps.visit", summary).target(target);
    record(action, Actor::Ghostex, Outcome::Done, None);
}

/// Shows it on this computer's page. Written when it is new or changed, and now and then for its
/// last use.
async fn remember(state: &Arc<AppState>, visitor: Visitor) {
    let same = |known: &Visitor| {
        (&known.server_id, &known.app_id) == (&visitor.server_id, &visitor.app_id)
            && (&known.name, &known.computer, known.level)
                == (&visitor.name, &visitor.computer, visitor.level)
            && visitor.last_used_at_ms - known.last_used_at_ms < 60_000
    };
    let service = &state.outside_apps;
    if service.runtime.store.read(|apps| apps.visitors().any(same)) {
        return;
    }
    let noted = move |runtime: &super::door::Runtime| {
        // It works without this too; the record above has every call.
        let _ = runtime.store.change(|apps| apps.note_visitor(visitor));
    };
    let _ = service.off_thread(noted).await;
    service.changed();
}

/// The user stops such an app here, or lets it go on.
pub(super) async fn stop(
    service: &super::Service,
    server_id: &str,
    app_id: &str,
    stop: bool,
) -> Result<Closed, String> {
    if stop {
        service.runtime.visits.forget(server_id, app_id);
        let closing = Closing::Visitor(server_id.to_string(), app_id.to_string());
        return Ok(service.close(closing).await);
    }
    let (server_id, app_id) = (server_id.to_string(), app_id.to_string());
    let go_on = move |runtime: &super::door::Runtime| {
        runtime.store.change(|apps| {
            if let Some(visitor) = apps.visitor_mut(&server_id, &app_id) {
                visitor.stopped = false;
            }
        })
    };
    service.off_thread(go_on).await??;
    service.changed();
    Ok(Closed::Saved)
}

pub(crate) async fn handle_outside_app_call_http(
    state: Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let refuse = |status, code, message: &str, request_id| {
        let error = rpc_error(code, message, Some(request_id));
        routed_json(Some(endpoint_path.clone()), status, error)
    };
    let Principal::Peer {
        server_id, name, ..
    } = caller
    else {
        let message = "Only another computer's Ghostex uses this.";
        return refuse(StatusCode::FORBIDDEN, "forbidden", message, request_id);
    };
    let params = match read_domain_rpc_params(body) {
        Ok(params) => Value::Object(params.clone()),
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let answer = match params["op"].as_str().unwrap_or_default() {
        "tool" => match tool(&state, server_id, name, &params).await {
            Ok(said) => json!({ "said": said }),
            Err(no) => json!({ "no": no }),
        },
        "still" => {
            let app_id = params["appId"].as_str().unwrap_or_default();
            elsewhere::still(&state, server_id, app_id)
        }
        "projects" => {
            let known = state.clone();
            let offered = move || super::reach::offered(&known);
            match tokio::task::spawn_blocking(offered).await {
                Ok(Ok(projects)) => json!({ "projects": projects }),
                _ => {
                    let message = "Its projects couldn't be read. Try again.";
                    return refuse(StatusCode::BAD_GATEWAY, "failed", message, request_id);
                }
            }
        }
        _ => {
            let message = "This Ghostex doesn't know that yet.";
            return refuse(StatusCode::BAD_REQUEST, "badRequest", message, request_id);
        }
    };
    routed_json(
        Some(endpoint_path.clone()),
        StatusCode::OK,
        rpc_success(request_id, answer),
    )
}

#[cfg(test)]
#[path = "visits_tests.rs"]
mod tests;
