//! The lineup a coordinator's threads (and a New Coordinator form) can start on, built from the
//! sidebar HUD's launchers and the model catalog gxserver serves.

use ghostex_gx_chat_core::menus::orchestrator_effort::{
    default_orchestrator_effort, orchestrator_may_use,
};
use ghostex_gx_chat_core::protocol::{
    coordinator_default_model_label, coordinator_launch_takes_effort,
    coordinator_launch_takes_model, coordinator_model_label,
};
use ghostex_gx_protocol::agent_presets::{agent_offers_model, is_neon_hub};
use serde_json::{json, Value};

use super::{coordinator_launcher_family as agent_family, DEFAULT_CLAUDE_COORDINATOR_MODEL};
use crate::paths::GxserverPaths;

/// What `ghostex coordinator options --json` prints, from `/api/readSidebarHud`'s answer: each
/// agent a coordinator can run on, its models and their efforts. Settings > Coordinators offers
/// the same lineup (setup_lineup.rs keeps its current models, or every enabled model for
/// OpenCode).
pub fn coordinator_options_from_hud(hud: &Value, paths: &GxserverPaths) -> Value {
    crate::agent_model_catalog::adopt_cached_copy(paths);
    let catalog = crate::agent_model_catalog::current();
    let effort_label = |effort: &str| {
        catalog
            .pointer(&format!("/effortLabels/{effort}"))
            .and_then(Value::as_str)
            .unwrap_or(effort)
            .to_string()
    };
    let mut agents: Vec<(&str, Value)> = hud["agents"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|row| {
            // Any agent may run a coordinator (Q2980, COORDINATOR_AGENT_FAMILIES in gx-protocol):
            // one outside the coordinator families is listed without a lineup and starts on its own
            // model. The Claude (cloud) agent runs on claude.ai's computers, where no `ghostex` CLI
            // runs, so it is left out.
            let agent_id = row["agentId"].as_str().unwrap_or_default();
            if agent_id.is_empty() || agent_id == "claude-cloud" {
                return None;
            }
            let family = agent_family(row).unwrap_or_default();
            // An agent whose launch takes no model starts on its configured one, so its form shows
            // no model choice; one whose launch takes no effort shows no effort choice.
            let lineup = coordinator_launch_takes_model(family)
                .then(|| catalog.pointer(&format!("/agents/{family}")))
                .flatten();
            let takes_effort = coordinator_launch_takes_effort(family);
            let agent_efforts = lineup
                .and_then(|agent| agent.get("efforts"))
                .cloned()
                .unwrap_or_else(|| json!([]));
            // A "keep the agent's own model" row for an agent `coordinator_default_model_label`
            // names (none today; OpenCode's lineup marks its own default row, issue #1165).
            let keep_default = lineup.and(coordinator_default_model_label(family)).map(|label| {
                json!({ "value": "", "label": label, "default": true, "efforts": [], "threadEfforts": [], "defaultEffort": null })
            });
            let models: Vec<Value> = keep_default
                .into_iter()
                .chain(lineup
                .and_then(|agent| agent.get("models"))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter(|model| {
                    agent_offers_model(agent_id, model["value"].as_str().unwrap_or_default())
                })
                .map(|model| {
                    let levels: Vec<&str> = model
                        .get("efforts")
                        .unwrap_or(&agent_efforts)
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|_| takes_effort)
                        .collect();
                    let ordered = super::setup_lineup::lowest_first(&levels);
                    let listed = |coordinator: bool| -> Vec<Value> {
                        ordered
                            .iter()
                            .filter(|effort| !coordinator || orchestrator_may_use(effort))
                            .map(|effort| json!({ "value": effort, "label": effort_label(effort) }))
                            .collect()
                    };
                    json!({
                        "value": model["value"],
                        "label": coordinator_model_label(
                            family,
                            model["value"].as_str().unwrap_or_default(),
                            model["label"].as_str().unwrap_or_default(),
                        ),
                        "default": model.get("default").and_then(Value::as_bool) == Some(true),
                        // Under the picker's Legacy models: the setup page never offers it.
                        "legacy": model.get("group").and_then(Value::as_str) == Some("legacy"),
                        // The levels the coordinator itself may run on (CDXC:Coordinators 2026-12-22 in packages/gx-chat-core/src/menus/orchestrator_effort.rs).
                        "efforts": listed(true),
                        // CDXC:Coordinators 2026-12-07 DECISION:
                        // User, on Settings > Coordinators > Thread models: "please make them dropdowns so i can pick any effort i want". A thread may run at every level its model has (Max and the like too).
                        "threadEfforts": listed(false),
                        "defaultEffort": default_orchestrator_effort(&levels),
                    })
                }))
                .collect();
            // Neon Hub starts on its own default (agent_model_pins.rs `default_key`).
            let preferred_value = if is_neon_hub(agent_id) {
                crate::agent_model_pins::resolve_launch_default(agent_id, None)
                    .map(|pin| pin.model)
            } else {
                crate::agent_model_catalog::preferred_default_model(family)
                    .map(|(value, _, _)| value)
            };
            let default_model = preferred_value
                .as_deref()
                .and_then(|wanted| {
                    models
                        .iter()
                        .find(|model| model["value"].as_str() == Some(wanted))
                })
                .or_else(|| {
                    models.iter().find(|model| {
                        family == "claude" && model["value"] == DEFAULT_CLAUDE_COORDINATOR_MODEL
                    })
                })
                .or_else(|| {
                    models.iter().find(|model| {
                        model["default"] == true
                            && model["value"].as_str().is_some_and(|v| {
                                !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(v)
                            })
                    })
                })
                .or_else(|| {
                    models.iter().find(|model| {
                        model["value"].as_str().is_some_and(|v| {
                            !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(v)
                        })
                    })
                })
                .or_else(|| models.first())
                .map(|model| model["value"].clone())
                .unwrap_or(Value::Null);
            Some((
                family,
                json!({
                    "agentId": row["agentId"].as_str().unwrap_or_default(),
                    "name": row.get("name").and_then(Value::as_str).unwrap_or(agent_id),
                    "family": family,
                    "icon": row.get("icon").and_then(Value::as_str).unwrap_or_default(),
                    "models": models,
                    "defaultModel": default_model,
                    "skillLine": crate::coordinators::coordinator_skill_line(family),
                }),
            ))
        })
        .collect();
    agents.sort_by_key(|(family, _)| *family != "claude");
    let agents: Vec<Value> = agents.into_iter().map(|(_, agent)| agent).collect();
    json!({
        "agents": agents,
        // CDXC:Coordinators 2026-10-17 SEE-ALSO: packages/gx-chat-core/src/menus/orchestrator_effort.rs (up to XHigh); each model's own `defaultEffort` is High (or its highest level at or below High), and this is the level where the model has it.
        "defaultEffort": "high",
    })
}
