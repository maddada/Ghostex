//! Settings > Coordinators' Thread models rows: the new session's model picker (gx-chat-core
//! `menus/picker/standalone.rs`), as Settings > Autopilot's supervisor rows and Settings > Agents'
//! Title Generation Agent draw it, over the agents a coordinator can start threads on. The picks
//! stay in the shared coordinator setup (coordinators/settings.rs): a pick here saves through the
//! same change `/api/setCoordinatorSettings` takes, so `start-thread`, `ghostex coordinator setup`
//! and an older client's two selects read the same agent, model and effort.
//!
//! - `op: "menu"`: `kind` (`large`, `focused` or `simple`), the view the client keeps (`tab`,
//!   `query`, `legacyOpen`) and its starred models (`favorites`); answers `{ menu }`.
//! - `op: "pick"`: the same, plus `key` (a row of the open tab, with `effort` when the keyboard or
//!   the slider moved one) or `trait: { id, value }` (Reasoning or Context Window); saves
//!   it and answers `{ pick, menu, page }` (`page` is `/api/setCoordinatorSettings`'s answer, so
//!   the page's buttons read the new pick).
//!
//! Both take `at`, which model of the kind's list is meant (the first without it). One past the
//! last is a model to add: its menu has nothing picked, and a pick there adds it.
//!
//! CDXC:Coordinators 2026-12-08 DECISION:
//! User, on the Title Generation Agent's picker: "please show this picker everywhere in settings we show ability to pick a model so we don't block picking models, for example in coordinator picks also, no need for 2 dropdowns just show this picker instead". Each Thread models row is one picker button (agent, model and effort) instead of the agent · model and effort selects. Supersedes the 2026-12-07 two-select rows (the effort list is the picker's Reasoning list, every level the model has).
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/coordinators/work_picker.rs (the rows).

use ghostex_gx_chat_core::menus::picker::model_menu::MODEL_MENU_PROVIDERS;
use ghostex_gx_chat_core::menus::picker::model_picker::{
    model_picker_provider, ModelPickerProvider,
};
use ghostex_gx_chat_core::menus::picker::standalone::{
    standalone_model_menu, standalone_pick_row, standalone_pick_trait, StandalonePick,
};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::autopilot_supervisor_menu::{catalog, favorites, view};
use crate::domain::{DomainRepository, DomainStateError};

pub(crate) const COORDINATOR_WORK_MENU_ENDPOINT: &str = "/api/coordinatorWorkMenu";

/// The kinds of work as the page names them, each with its index in the shared setup.
const KINDS: [(&str, usize); 3] = [("large", 0), ("focused", 1), ("simple", 2)];

/// An agent of the coordinator lineup: its id and its tab in the picker.
struct LineupAgent {
    id: String,
    provider: Option<ModelPickerProvider>,
}

/// CDXC:Coordinators 2026-12-16 DECISION:
/// GitHub #1698, user: "we'll add ZCode to that picker" (Thread models offered only Claude Code and OpenCode for a ZCode user). A ZCode agent gets a tab here from its family, though no chat maps to ZCode's tab (`ModelPickerProvider::Zcode`), and its thread starts on the picked model through a `/model` line ahead of its brief, like an OpenCode thread (agents/launch_plan.rs).
fn thread_only_provider(family: &str) -> Option<ModelPickerProvider> {
    (family == "zcode").then_some(ModelPickerProvider::Zcode)
}

/// The picker's tabs: the providers of the agents that can start threads, in the picker's order.
fn providers(agents: &[LineupAgent]) -> Vec<ModelPickerProvider> {
    MODEL_MENU_PROVIDERS
        .into_iter()
        .filter(|provider| agents.iter().any(|agent| agent.provider == Some(*provider)))
        .collect()
}

/// The lineup agent a tab's pick starts threads on: the one named like the tab, else the first.
fn agent_for(agents: &[LineupAgent], provider: &str) -> Option<String> {
    let matching = || {
        agents
            .iter()
            .filter(move |agent| agent.provider.map(|p| p.as_str()) == Some(provider))
    };
    matching()
        .find(|agent| agent.id == provider)
        .or_else(|| matching().next())
        .map(|agent| agent.id.clone())
}

fn kind_index(params: &Map<String, Value>) -> Result<(&'static str, usize), DomainStateError> {
    let kind = params
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let kind = if kind == "hard" { "focused" } else { kind };
    KINDS
        .into_iter()
        .find(|(name, _)| *name == kind)
        .ok_or_else(|| DomainStateError::bad_request("kind is large, focused or simple."))
}

/// The agents that can start threads, and each kind's saved models as the setup keeps them.
fn read_state(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Result<(Vec<LineupAgent>, [Vec<Value>; 3]), DomainStateError> {
    let lineup = crate::coordinators::agents_here(repository)?;
    let (setup, _) = crate::coordinators::shared_setup(db, &lineup)?;
    let agents = lineup
        .into_iter()
        .map(|agent| LineupAgent {
            provider: model_picker_provider(Some(agent.icon.as_str()))
                .or_else(|| model_picker_provider(Some(agent.family.as_str())))
                .or_else(|| model_picker_provider(Some(agent.id.as_str())))
                .or_else(|| thread_only_provider(&agent.family)),
            id: agent.id,
        })
        .collect();
    Ok((
        agents,
        [0, 1, 2].map(|index| {
            let models = setup.models(index);
            models.iter().map(|pick| pick.to_json()).collect()
        }),
    ))
}

/// A saved pick as the picker reads it, when its agent has a tab there.
fn standalone(agents: &[LineupAgent], saved: &Value) -> Option<StandalonePick> {
    let text = |key: &str| saved[key].as_str().unwrap_or_default().to_string();
    let provider = agents
        .iter()
        .find(|agent| agent.id == text("agent"))?
        .provider?;
    Some(StandalonePick {
        agent: provider.as_str().to_string(),
        model: text("model"),
        effort: text("effort"),
    })
}

/// `noRoom` of a `/api/readCoordinatorSettings` asked with `{ room: true }`: the models of its
/// Thread models that new threads skip now, `[{ agent, model, until, signedOut }]`. Read from the
/// accounts as Ghostex keeps them; left out while those can't be read.
pub(crate) fn add_models_without_room(state: &crate::server::AppState, page: &mut Value) {
    if !page["setup"].is_object() {
        return;
    }
    let mut roster = Map::new();
    roster.insert("operation".into(), json!("roster"));
    roster.insert("cachedOnly".into(), json!(true));
    if let Ok(roster) = crate::accounts::endpoint::dispatch(state, &roster) {
        page["noRoom"] = json!(crate::coordinators::agent_room::models_without_room(
            &page["setup"],
            &roster,
            chrono::Utc::now()
        ));
    }
}

fn menu_for(
    agents: &[LineupAgent],
    pick: Option<&StandalonePick>,
    params: &Map<String, Value>,
) -> Option<Value> {
    catalog().map(|catalog| {
        standalone_model_menu(
            &catalog,
            &providers(agents),
            pick,
            &view(params),
            &favorites(params),
        )
    })
}

pub(crate) fn handle_coordinator_work_menu(
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let op = params.get("op").and_then(Value::as_str).unwrap_or_default();
    let (agents, saved) = read_state(db, repository)?;
    let at = params.get("at").and_then(Value::as_u64).unwrap_or(0) as usize;
    match op {
        "menu" => {
            let (_, index) = kind_index(params)?;
            let pick = saved[index]
                .get(at)
                .and_then(|pick| standalone(&agents, pick));
            Ok(json!({ "menu": menu_for(&agents, pick.as_ref(), params) }))
        }
        "pick" => {
            let (kind, index) = kind_index(params)?;
            let current = saved[index]
                .get(at)
                .and_then(|pick| standalone(&agents, pick));
            let next = if let Some(change) = params.get("trait").and_then(Value::as_object) {
                let current = current.ok_or_else(|| {
                    DomainStateError::bad_request(
                        "Pick a model before its reasoning or context window.",
                    )
                })?;
                standalone_pick_trait(
                    &current,
                    change.get("id").and_then(Value::as_str).unwrap_or_default(),
                    change
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )
            } else {
                let key = params
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| DomainStateError::bad_request("key or trait is required."))?;
                let catalog = catalog().ok_or_else(|| {
                    DomainStateError::bad_request("Ghostex has no model lineup yet.")
                })?;
                standalone_pick_row(
                    &catalog,
                    &providers(&agents),
                    current.as_ref(),
                    &view(params),
                    &favorites(params),
                    key,
                    params.get("effort").and_then(Value::as_str),
                )
                .ok_or_else(|| DomainStateError::bad_request("That model isn't in the picker."))?
            };
            let agent = agent_for(&agents, &next.agent).ok_or_else(|| {
                DomainStateError::bad_request(format!(
                    "No agent \"{}\" can start threads here.",
                    next.agent
                ))
            })?;
            let mut work = json!({ "kind": kind, "at": at, "agent": agent, "model": next.model });
            if !next.effort.is_empty() {
                work["effort"] = json!(next.effort);
            }
            let change = json!({ "work": work });
            let page = crate::coordinators::handle_coordinator_settings_endpoint(
                "/api/setCoordinatorSettings",
                db,
                repository,
                change.as_object().expect("built as an object"),
                true,
            )?;
            // The setup's own key for the kind: `hard` for focused work.
            let key = ["large", "hard", "simple"][index];
            let pick = match at.checked_sub(1) {
                None => page["setup"]["work"][key].clone(),
                Some(after) => page["setup"]["then"][key][after].clone(),
            };
            let menu = menu_for(&agents, standalone(&agents, &pick).as_ref(), params);
            Ok(json!({ "pick": pick, "menu": menu, "page": page }))
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown op \"{other}\": use menu or pick."
        ))),
    }
}
