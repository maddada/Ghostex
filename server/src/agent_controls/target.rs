//! The things an agent may change for the user, each read and written one way: a change is a target
//! with the value it had and the value it got, so undoing one writes the old value back.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::Result;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::{internal_rpc, zmx_http::save_settings_patch, AppState};
use crate::storage::open_gxserver_database;

const SAVE_TIMEOUT_MS: u64 = 10_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Target {
    /// Saved settings; the value is `{ key: value }`, `null` for one that was never saved.
    Settings {
        keys: Vec<String>,
    },
    /// An installed extension's on/off.
    Extension {
        id: String,
    },
    /// The agent, model and effort new threads use for one kind of work.
    ThreadModel {
        work: String,
    },
    /// The models a case of a coordinator's Control panel uses, in order; `when` is the case's own
    /// words, none for everything else.
    #[serde(rename_all = "camelCase")]
    CaseModels {
        project_id: String,
        session_id: String,
        when: String,
    },
    /// One kind of work, as Settings or a coordinator's Control panel has it; `null` for none. In a
    /// Control panel that is a kind only there, or its changes to one of Settings.
    #[serde(rename_all = "camelCase")]
    WorkKind {
        id: String,
        /// The coordinator, none for Settings.
        coordinator: Option<(String, String)>,
    },
    /// Whether a thread whose model runs out goes on with the next one by itself.
    CarryOn {},
    /// What new threads do when an agent runs low: `{ lowUsage, otherAgent }`.
    LowUsage {},
    /// Whether an agent is offered.
    AgentShown {
        id: String,
    },
    /// Whether a project is in the sidebar or in Recent Projects.
    ProjectOpen {
        id: String,
    },
    /// The whole Spaces document.
    Spaces {},
    /// This computer's short name.
    ComputerName {},
    ComputerIcon {},
    /// Something done that has nothing to put back.
    Told {},
    /// One Control panel switch, by the number its own list gives the change.
    #[serde(rename_all = "camelCase")]
    Panel {
        project_id: String,
        session_id: String,
        number: u64,
    },
}

fn failed(message: String) -> DomainStateError {
    DomainStateError::bad_request(message)
}

async fn call(state: &Arc<AppState>, path: &str, params: Value) -> Result<Value> {
    internal_rpc(state, path, params).await.map_err(failed)
}

/// The kind of work `word` names, by id, name or fixed word, in a `/api/readCoordinatorSettings`.
pub(super) fn kind_in(view: &Value, word: &str) -> Result<Value> {
    let fixed = crate::coordinators::kinds::fixed_word(word)
        .map(|index| crate::coordinators::setup_lineup::KINDS[index].0);
    let wanted = word.trim().to_lowercase();
    let rows = view["setup"]["allKinds"].as_array();
    let rows = rows.map(Vec::as_slice).unwrap_or_default();
    let named = |row: &&Value| {
        row["id"] == word
            || row["name"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_lowercase()
                == wanted
    };
    rows.iter()
        .find(|row| match fixed {
            Some(id) => row["id"] == id,
            None => named(row),
        })
        .cloned()
        .ok_or_else(|| {
            let names: Vec<&str> = rows
                .iter()
                .map(|row| match row["id"].as_str().unwrap_or_default() {
                    "hard" => "focused",
                    id @ ("large" | "simple") => id,
                    _ => row["name"].as_str().unwrap_or_default(),
                })
                .collect();
            failed(format!(
                "No kind of work is called \"{word}\". There are: {}.",
                names.join(", ")
            ))
        })
}

/// The saved values of `keys`, `null` where nothing is saved.
pub(super) fn saved_settings(state: &AppState, keys: &[String]) -> Value {
    let settings = crate::shared_settings_file::read_shared_settings(&state.paths);
    let value = |key: &String| {
        settings
            .as_ref()
            .and_then(|settings| settings.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    };
    Value::Object(keys.iter().map(|key| (key.clone(), value(key))).collect())
}

impl Target {
    pub(super) async fn read(&self, state: &Arc<AppState>) -> Result<Value> {
        Ok(match self {
            Self::Settings { keys } => saved_settings(state, keys),
            Self::Extension { id } => {
                let list = state
                    .extension_registry
                    .list()
                    .map_err(|error| failed(error.message))?;
                let found = list.iter().find(|extension| extension.id == *id);
                json!(
                    found
                        .ok_or_else(|| failed(format!("\"{id}\" is not installed.")))?
                        .state
                        .enabled
                )
            }
            Self::ThreadModel { work } => {
                let view = call(state, "/api/readCoordinatorSettings", json!({})).await?;
                let named = |row: &Value| json!({ "agent": row["agent"], "model": row["model"], "effort": row["effort"] });
                let kind = kind_in(&view, work)?;
                let models = kind["models"].as_array().cloned().unwrap_or_default();
                let mut models = models.iter().map(named);
                let mut value = models.next().unwrap_or_default();
                let then: Vec<Value> = models.collect();
                if !then.is_empty() {
                    value["then"] = json!(then);
                }
                value
            }
            Self::WorkKind {
                id,
                coordinator: None,
            } => {
                let view = call(state, "/api/readCoordinatorSettings", json!({})).await?;
                kind_in(&view, id).unwrap_or_default()
            }
            Self::WorkKind {
                id,
                coordinator: Some(key),
            } => {
                let db = crate::joined_chat::switch::open(state)?;
                json!(crate::coordinators::control::kind_row(&db, key, id)?)
            }
            Self::CaseModels {
                project_id,
                session_id,
                when,
            } => {
                let db = crate::joined_chat::switch::open(state)?;
                let key = (project_id.clone(), session_id.clone());
                let config = crate::coordinators::control::config(&db, &key)?;
                let case = config
                    .rules
                    .iter()
                    .position(|rule| rule.when == *when)
                    .map_or("default".to_string(), |at| (at + 1).to_string());
                let (found, models) = crate::coordinators::control::case_models(&db, &key, &case)?;
                if found != *when {
                    return Err(failed(
                        "That case is no longer in the Control panel.".to_string(),
                    ));
                }
                json!(models)
            }
            Self::CarryOn {} => {
                let view = call(state, "/api/readCoordinatorSettings", json!({})).await?;
                json!(view["setup"]["carryOn"] != false)
            }
            Self::LowUsage {} => {
                let setup = call(state, "/api/readCoordinatorSettings", json!({})).await?["setup"]
                    ["lowUsage"]
                    .take();
                json!({ "lowUsage": setup["choice"], "otherAgent": setup["otherAgent"] })
            }
            Self::AgentShown { id } => {
                let hud = call(
                    state,
                    "/api/readSidebarHud",
                    json!({ "includeAgentRoster": true }),
                )
                .await?;
                json!(hud["agents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|agent| agent["agentId"] == id.as_str()))
            }
            Self::ProjectOpen { id } => {
                let db = open_gxserver_database(&state.paths)
                    .map_err(|error| failed(error.to_string()))?;
                let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
                let project = repository
                    .get_project(id)?
                    .ok_or_else(|| failed("That project is no longer here.".into()))?;
                json!(project["isRecentProject"] != true)
            }
            Self::Spaces {} => {
                call(state, "/api/readSidebarSpaces", json!({})).await?["sidebarSpaces"].take()
            }
            Self::ComputerName {} => {
                call(state, "/api/computerIcon", json!({})).await?["shortName"].take()
            }
            Self::ComputerIcon {} => {
                call(state, "/api/computerIcon", json!({})).await?["icon"].take()
            }
            Self::Told {} => Value::Null,
            Self::Panel {
                project_id,
                session_id,
                number,
            } => {
                let view = call(
                    state,
                    "/api/coordinatorControlPanel",
                    json!({ "op": "changes", "projectId": project_id, "sessionId": session_id }),
                )
                .await?;
                let change = view["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|change| change["number"] == *number)
                    .cloned()
                    .unwrap_or(Value::Null);
                // Its own list knows whether it still stands.
                if change["canUndo"] == true {
                    json!("stands")
                } else {
                    json!("gone")
                }
            }
        })
    }

    pub(super) async fn write(&self, state: &Arc<AppState>, value: &Value) -> Result<()> {
        let on = value.as_bool() == Some(true);
        match self {
            Self::Settings { keys } => {
                let mut patch = Map::new();
                for key in keys {
                    let saved = match &value[key] {
                        Value::Null => ghostex_settings_catalog::default_value(key)
                            .map(|value| {
                                use ghostex_settings_catalog::json::ToJson;
                                value.to_json().to_value()
                            })
                            .ok_or_else(|| {
                                failed(format!("\"{key}\" has no value to go back to."))
                            })?,
                        saved => saved.clone(),
                    };
                    patch.insert(key.clone(), saved);
                }
                let payload = json!({ "patch": patch, "source": "agentControls" });
                let payload = payload.as_object().cloned().unwrap_or_default();
                save_settings_patch(state, payload, SAVE_TIMEOUT_MS)
                    .await
                    .map_err(|error| failed(error.message))?;
            }
            Self::Extension { id } => {
                call(
                    state,
                    "/api/updateExtensionState",
                    json!({ "id": id, "patch": { "enabled": on } }),
                )
                .await?;
            }
            Self::ThreadModel { work } => {
                // The first by itself too: a Ghostex from before lists reads only that.
                let first = json!({ "agent": value["agent"], "model": value["model"], "effort": value["effort"] });
                let mut change = json!({ "work": first });
                change["work"]["kind"] = json!(work);
                change["work"]["list"] = std::iter::once(&first)
                    .chain(value["then"].as_array().into_iter().flatten())
                    .cloned()
                    .collect();
                call(state, "/api/setCoordinatorSettings", change).await?;
            }
            Self::CaseModels {
                project_id,
                session_id,
                when,
            } => {
                let models: Vec<crate::coordinators::control::RuleModel> =
                    serde_json::from_value(value.clone())
                        .map_err(|error| failed(error.to_string()))?;
                let db = crate::joined_chat::switch::open(state)?;
                let key = (project_id.clone(), session_id.clone());
                let repo = DomainRepository::new(&db, &state.metadata.server_id);
                crate::coordinators::control::set_case_models(&db, &repo, &key, when, &models)?;
            }
            Self::WorkKind {
                id,
                coordinator: None,
            } => {
                let change = if value.is_null() {
                    json!({ "removeKind": id })
                } else {
                    let fixed = crate::coordinators::kinds::fixed_index(id).is_some();
                    let row = value.as_object().cloned().unwrap_or_default();
                    let mut row: Map<String, Value> = row
                        .into_iter()
                        .filter(|(key, _)| {
                            !fixed || !["name", "when", "otherProvider"].contains(&key.as_str())
                        })
                        .collect();
                    row.insert("restore".into(), json!(true));
                    json!({ "kind": row })
                };
                call(state, "/api/setCoordinatorSettings", change).await?;
            }
            Self::WorkKind {
                id,
                coordinator: Some(key),
            } => {
                let row = serde_json::from_value(value.clone())
                    .map_err(|error| failed(error.to_string()))?;
                let db = crate::joined_chat::switch::open(state)?;
                let repo = DomainRepository::new(&db, &state.metadata.server_id);
                crate::coordinators::control::put_kind_row(&db, &repo, key, id, row)?;
            }
            Self::CarryOn {} => {
                let change = json!({ "carryOn": value });
                call(state, "/api/setCoordinatorSettings", change).await?;
            }
            Self::LowUsage {} => {
                call(state, "/api/setCoordinatorSettings", value.clone()).await?;
            }
            Self::AgentShown { id } => {
                call(
                    state,
                    "/api/mutateSidebarHudSettings",
                    json!({ "target": "agent", "operation": "setEnabled", "agentId": id, "enabled": on }),
                )
                .await?;
            }
            Self::ProjectOpen { id } => {
                let path = if on {
                    "/api/restoreRecentProject"
                } else {
                    "/api/closeProjectToRecent"
                };
                call(state, path, json!({ "projectId": id })).await?;
            }
            Self::Spaces {} => {
                call(state, "/api/updateSidebarSpaces", json!({ "state": value })).await?;
            }
            Self::ComputerName {} => {
                let name = value.as_str().unwrap_or_default();
                call(
                    state,
                    "/api/setComputerShortName",
                    json!({ "shortName": name }),
                )
                .await?;
            }
            Self::ComputerIcon {} => {
                let icon = value.as_str().unwrap_or_default();
                call(state, "/api/setComputerIcon", json!({ "icon": icon })).await?;
            }
            // Undone through its own route (`undo` in mod.rs), which knows who undoes it.
            Self::Panel { .. } | Self::Told {} => {}
        }
        Ok(())
    }

    /// Why `caller_is_user` may not write `value` back, when only the user may: a setting the API
    /// never raises, whoever changed it.
    pub(super) fn write_refusal(
        &self,
        state: &Arc<AppState>,
        value: &Value,
        caller_is_user: bool,
    ) -> Option<String> {
        let Self::Settings { keys } = self else {
            return None;
        };
        let patch: Map<String, Value> = keys
            .iter()
            .filter(|key| !value[key.as_str()].is_null())
            .map(|key| (key.clone(), value[key.as_str()].clone()))
            .collect();
        let refused =
            crate::settings_agent_writable::refused_keys_for_caller(&patch, caller_is_user, false);
        // The feature switches agents turn on and off here are not settings of their own.
        let mut refused: Vec<String> = refused
            .into_iter()
            .filter(|key| super::controls::feature_of_switch(key).is_none())
            .collect();
        // One that was never saved goes back to its default, which may be on.
        let all: Map<String, Value> = keys
            .iter()
            .map(|key| (key.clone(), value[key.as_str()].clone()))
            .collect();
        refused.extend(crate::settings_agent_writable::sync_switches_refused(
            state,
            &all,
            caller_is_user,
        ));
        (!refused.is_empty())
            .then(|| crate::settings_agent_writable::refusal_message(&refused, all.len()))
    }
}
