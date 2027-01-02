//! What an agent asks to change, turned into one target, its new value and the plain sentence the
//! user reads on the approval card and in the list of changes.

use std::sync::Arc;

use ghostex_gx_chat_core::menus::catalog::{canonical_model_family, is_placeholder_model_value};
use ghostex_settings_catalog::built_in_extensions as features;
use serde_json::{json, Map, Value};

use super::target::{kind_in, Target};
use super::Result;
use crate::agent_model_pins::{
    AGENT_DEFAULT_EFFORTS_SETTING_KEY, AGENT_DEFAULT_MODELS_SETTING_KEY,
};
use crate::coordinators::kinds::Kind;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::{internal_rpc, AppState};
use crate::storage::open_gxserver_database;

/// One change, ready to make.
#[derive(Clone, Debug)]
pub(super) struct Plan {
    pub(super) target: Target,
    pub(super) value: Value,
    /// What the card asks: "Turn on Session notes".
    pub(super) ask: String,
    /// What the list says once it is done: "Turned on Session notes".
    pub(super) done: String,
    /// An agent waits for the user's tap first.
    pub(super) asks_first: bool,
}

fn bad(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn wanted_on(params: &Map<String, Value>) -> Result<bool> {
    params
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| bad("Say on or off."))
}

/// "Session notes", "session-notes" and "sessionNotes" are one name.
fn key_of(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Features only the user turns on and off, outside any card.
///
/// CDXC:AgentControls 2026-12-24 WHY: CLIProxyAPI and GBots each decided earlier that only the user switches them (`ghostex extensions builtin`), and Debugging opens the app's own diagnostics. The user's pick to let agents switch features named none of them, so those decisions stand.
const USER_ONLY_FEATURES: &[&str] = &[
    features::CLI_PROXY_API,
    features::GBOTS,
    features::DEBUGGING,
];

#[derive(Clone, Debug)]
pub(super) struct Feature {
    id: String,
    title: String,
    /// The setting that switches a built-in one, and whether `true` means on; `None` for an
    /// installed extension.
    switch: Option<(&'static str, bool)>,
    on: bool,
    user_only: bool,
}

impl Feature {
    pub(super) fn view(&self) -> Value {
        json!({
            "id": self.id,
            "title": self.title,
            "on": self.on,
            "installed": self.switch.is_none(),
            "userOnly": self.user_only,
        })
    }
}

/// The built-in feature setting `key` switches, for those an agent may ask for.
pub(crate) fn feature_of_switch(key: &str) -> Option<&'static str> {
    features::feature_switched_by(key).filter(|id| !USER_ONLY_FEATURES.contains(id))
}

/// Whether writing `value` to `target` is one of the changes an agent asks about first: another
/// thread model, or a feature or extension turned on. An undo asks for the same things.
pub(super) fn asks_first(target: &Target, value: &Value) -> bool {
    match target {
        Target::ThreadModel { .. }
        | Target::CaseModels { .. }
        | Target::WorkKind { .. }
        | Target::CarryOn {}
        | Target::LowUsage {} => true,
        Target::Extension { .. } => value != &json!(false),
        Target::Settings { keys } => keys.iter().any(|key| {
            let Some(id) = feature_of_switch(key) else {
                return false;
            };
            // No saved value is the default, which may be on.
            let enables = features::switch_key(id).is_none_or(|(_, enables)| enables);
            value[key].as_bool() != Some(!enables)
        }),
        _ => false,
    }
}

/// Every feature with a switch here, then the installed extensions.
pub(super) fn feature_list(state: &AppState) -> Result<Vec<Feature>> {
    let settings = crate::shared_settings_file::read_shared_settings(&state.paths);
    let read = |key: &str| settings.as_ref()?.get(key)?.as_bool();
    let mut list: Vec<Feature> = features::switchable()
        .filter(|(id, _)| features::available_on(id, ghostex_settings_catalog::Platform::current()))
        .filter_map(|(id, title)| {
            Some(Feature {
                id: id.to_string(),
                title: title.to_string(),
                switch: Some(features::switch_key(id)?),
                on: features::on_with(id, read),
                user_only: USER_ONLY_FEATURES.contains(&id),
            })
        })
        .collect();
    let installed = state
        .extension_registry
        .list()
        .map_err(|error| bad(error.message))?;
    list.extend(installed.into_iter().map(|extension| Feature {
        title: extension.manifest.title.clone(),
        on: extension.state.enabled,
        id: extension.id,
        switch: None,
        user_only: false,
    }));
    Ok(list)
}

fn feature(state: &AppState, params: &Map<String, Value>) -> Result<Plan> {
    let on = wanted_on(params)?;
    let wanted = key_of(text(params, "name"));
    let list = feature_list(state)?;
    let found = list
        .iter()
        .find(|feature| key_of(&feature.id) == wanted || key_of(&feature.title) == wanted)
        .ok_or_else(|| {
            bad(format!(
                "No feature is called \"{}\". `ghostex features` lists them.",
                text(params, "name")
            ))
        })?;
    if found.user_only {
        return Err(bad(format!(
            "Only the user can turn {} on or off, in Settings > Extensions.",
            found.title
        )));
    }
    let (target, value) = match found.switch {
        Some((key, enables)) => (
            Target::Settings {
                keys: vec![key.to_string()],
            },
            json!({ key: on == enables }),
        ),
        None => (
            Target::Extension {
                id: found.id.clone(),
            },
            json!(on),
        ),
    };
    let way = if on { "on" } else { "off" };
    Ok(Plan {
        target,
        value,
        ask: format!("Turn {way} {}", found.title),
        done: format!("Turned {way} {}", found.title),
        asks_first: on,
    })
}

/// The agents threads can start on here, with their models and efforts.
async fn agents(state: &Arc<AppState>) -> Result<Vec<Value>> {
    let view = internal_rpc(
        state,
        "/api/readCoordinatorSettings",
        json!({ "allModels": true }),
    )
    .await
    .map_err(bad)?;
    Ok(view["agents"].as_array().cloned().unwrap_or_default())
}

fn find_agent<'a>(agents: &'a [Value], name: &str) -> Result<&'a Value> {
    let wanted = key_of(name);
    agents
        .iter()
        .find(|agent| {
            ["agentId", "name", "family"]
                .iter()
                .any(|key| key_of(agent[*key].as_str().unwrap_or_default()) == wanted)
        })
        .ok_or_else(|| {
            let names: Vec<&str> = agents
                .iter()
                .filter_map(|a| a["agentId"].as_str())
                .collect();
            bad(format!(
                "No agent \"{name}\" is turned on here. Use one of: {}.",
                names.join(", ")
            ))
        })
}

/// CDXC:Coordinators 2027-01-01 WHY: #3686. `models` is the setup's shortlist, where a newer GPT hides an older one that still runs. Settings saves any model the agent has, so a name not on the shortlist is looked up in `allModels` too.
fn find_model<'a>(agent: &'a Value, name: &str) -> Result<&'a Value> {
    let list = |key: &str| agent[key].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let (models, all) = (list("models"), list("allModels"));
    let wanted = key_of(name);
    models
        .iter()
        .chain(all.iter().filter(|model| {
            !is_placeholder_model_value(model["value"].as_str().unwrap_or_default())
        }))
        .find(|model| {
            ["value", "label"]
                .iter()
                .any(|key| key_of(model[*key].as_str().unwrap_or_default()) == wanted)
        })
        .ok_or_else(|| {
            let names: Vec<&str> = models.iter().filter_map(|m| m["value"].as_str()).collect();
            let more = if all.len() > models.len() {
                " `ghostex coordinator options` lists every model."
            } else {
                ""
            };
            bad(format!(
                "{} has no model \"{name}\". Use one of: {}.{more}",
                agent["name"].as_str().unwrap_or("This agent"),
                names.join(", ")
            ))
        })
}

/// The effort's value and label among `model`'s, by either.
fn find_effort(model: &Value, name: &str) -> Result<(String, String)> {
    let efforts = model["efforts"].as_array().cloned().unwrap_or_default();
    let words = |effort: &Value| {
        (
            effort["value"].as_str().unwrap_or_default().to_string(),
            effort["label"].as_str().unwrap_or_default().to_string(),
        )
    };
    let wanted = key_of(name);
    efforts
        .iter()
        .map(words)
        .find(|(value, label)| key_of(value) == wanted || key_of(label) == wanted)
        .ok_or_else(|| {
            let names: Vec<String> = efforts.iter().map(|effort| words(effort).0).collect();
            if names.is_empty() {
                bad("That model has no effort levels.")
            } else {
                bad(format!("Effort is one of: {}.", names.join(", ")))
            }
        })
}

/// The models `--models` names, first one first: "claude claude-opus-5-6 high, codex gpt-6". The
/// second word is the model's value and the third the effort; an agent alone gets its usual ones.
/// Answers them and how the card says them ("Claude Opus 5.6 at High effort, then Codex GPT-6").
fn model_list(agents: &[Value], list: &str) -> Result<(Vec<Value>, String)> {
    let mut models = Vec::new();
    let mut words = Vec::new();
    for one in list.split(',').map(str::trim).filter(|one| !one.is_empty()) {
        let mut parts = one.split_whitespace();
        let agent = find_agent(agents, parts.next().unwrap_or_default())?;
        let wanted = parts
            .next()
            .or_else(|| agent["defaultModel"].as_str())
            .unwrap_or_default();
        let model = find_model(agent, wanted)?;
        let effort = match parts.next() {
            Some(name) => Some(find_effort(model, name)?),
            None => find_effort(model, model["defaultEffort"].as_str().unwrap_or_default()).ok(),
        };
        if parts.next().is_some() {
            return Err(bad(format!(
                "\"{one}\" is not an agent, a model and an effort. Separate the models with commas."
            )));
        }
        let (effort, label) = effort.unwrap_or_default();
        let at = if label.is_empty() {
            String::new()
        } else {
            format!(" at {label} effort")
        };
        words.push(format!(
            "{} {}{at}",
            agent["name"].as_str().unwrap_or_default(),
            model["label"].as_str().unwrap_or_default()
        ));
        models.push(json!({
            "agent": agent["agentId"],
            "model": model["value"],
            "effort": effort,
        }));
    }
    if models.is_empty() || models.len() > crate::coordinators::MODELS_MAX {
        return Err(bad(format!(
            "Name one to {} models, the first one first.",
            crate::coordinators::MODELS_MAX
        )));
    }
    Ok((models, words.join(", then ")))
}

/// The models of one case of a coordinator's Control panel.
async fn case_models(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Plan> {
    let (models, words) = model_list(&agents(state).await?, text(params, "models"))?;
    let key = (
        text(params, "projectId").to_string(),
        text(params, "sessionId").to_string(),
    );
    let db = crate::joined_chat::switch::open(state)?;
    let (when, _) = crate::coordinators::control::case_models(&db, &key, text(params, "case"))?;
    let case = if when.is_empty() {
        "everything else".to_string()
    } else {
        format!("\"{when}\"")
    };
    Ok(Plan {
        target: Target::CaseModels {
            project_id: key.0,
            session_id: key.1,
            when,
        },
        value: json!(models),
        ask: format!("Use {words} for the Control panel case {case}"),
        done: format!("The Control panel case {case} now uses {words}"),
        asks_first: true,
    })
}

/// `/api/readCoordinatorSettings`, as it counts for `coordinator` or for everybody.
async fn settings_view(
    state: &Arc<AppState>,
    coordinator: Option<&(String, String)>,
) -> Result<Value> {
    let params = match coordinator {
        Some((project, session)) => {
            json!({ "coordinator": { "projectId": project, "sessionId": session } })
        }
        None => json!({}),
    };
    internal_rpc(state, "/api/readCoordinatorSettings", params)
        .await
        .map_err(bad)
}

/// The same approval retry must target the same row. A previous addition with the same
/// request may still exist under another name, so reserve its id even after a rename.
fn new_kind_id(request: Value, shared: &Value, local: &[Kind]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(request.to_string().as_bytes());
    let base = format!("kind-{}", hex::encode(&digest[..12]));
    let mut id = base.clone();
    let mut suffix = 1;
    while kind_in(shared, &id).is_ok() || local.iter().any(|row| row.id == id) {
        suffix += 1;
        id = format!("{base}-{suffix}");
    }
    id
}

#[test]
fn adding_a_renamed_kind_again_keeps_both_rows() {
    let mut setup = crate::coordinators::setup_lineup::playbook_setup(&[], &None);
    let request = json!(["studio", null, {"name": "Writing", "models": "Claude"}]);
    let first = new_kind_id(request.clone(), &json!({}), &[]);
    let mut row = Kind {
        id: first.clone(),
        name: "Writing".into(),
        ..Kind::default()
    };
    setup.set_kind(row.clone());
    row.name = "Articles".into();
    setup.set_kind(row.clone());
    let shared = json!({"setup": {"allKinds": setup.all_kinds()}});
    let next = new_kind_id(request.clone(), &shared, &[]);
    assert_ne!(first, next);
    assert_eq!(next, new_kind_id(request.clone(), &shared, &[]));
    assert_eq!(next, new_kind_id(request, &json!({}), &[row]));
    setup.set_kind(Kind {
        id: next.clone(),
        name: "Writing".into(),
        ..Kind::default()
    });
    assert_eq!(setup.kind_called("Articles").unwrap().id, first);
    assert_eq!(setup.kind_called("Writing").unwrap().id, next);
}

/// A kind of work added, changed or taken out, in Settings or (`here`) only in one coordinator.
async fn work_kind(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Plan> {
    let coordinator = (params.get("here") == Some(&json!(true))).then(|| {
        (
            text(params, "projectId").to_string(),
            text(params, "sessionId").to_string(),
        )
    });
    let place = if coordinator.is_some() {
        "in this coordinator only"
    } else {
        "in Settings"
    };
    let wanted = text(params, "name");
    if wanted.is_empty() {
        return Err(bad("Say which kind of work, by its name."));
    }
    let view = settings_view(state, coordinator.as_ref()).await?;
    let shared = settings_view(state, None).await?;
    let found = kind_in(&view, wanted).or_else(|error| match coordinator {
        // One this coordinator doesn't use.
        Some(_) => kind_in(&shared, wanted),
        None => Err(error),
    });
    let parse = |row: Value| serde_json::from_value::<Kind>(row).map_err(|e| bad(e.to_string()));
    let target = |id: &str| Target::WorkKind {
        id: id.to_string(),
        coordinator: coordinator.clone(),
    };
    let planned = |target: Target, value: Value, ask: String, done: String| Plan {
        target,
        value,
        ask,
        done,
        asks_first: true,
    };
    let what = text(params, "what");
    if what == "remove" || what == "useSettings" {
        let kind = parse(found?)?;
        let name = &kind.name;
        let from_settings = kind_in(&shared, &kind.id).is_ok();
        if what == "useSettings" {
            if coordinator.is_none() || !from_settings {
                return Err(bad(
                    "Only a kind of work from Settings that was changed in a coordinator goes back. Add --here.",
                ));
            }
            return Ok(planned(
                target(&kind.id),
                Value::Null,
                format!("Use \"{name}\" in this coordinator as Settings has it"),
                format!("This coordinator uses \"{name}\" as Settings has it"),
            ));
        }
        if coordinator.is_none() && kind.fixed() {
            return Err(bad(
                "The three fixed kinds stay. --here stops using one in this coordinator only.",
            ));
        }
        let value = if coordinator.is_some() && from_settings {
            json!(Kind {
                unused: true,
                ..kind.clone()
            })
        } else {
            Value::Null
        };
        return Ok(planned(
            target(&kind.id),
            value,
            format!("Stop using the kind of work \"{name}\" {place}"),
            format!("The kind of work \"{name}\" is no longer used {place}"),
        ));
    }
    let given = |key: &str| Some(text(params, key).to_string()).filter(|text| !text.is_empty());
    let (mut kind, adds) = match found {
        Ok(row) => (parse(row)?, false),
        Err(_) => (
            Kind {
                id: {
                    let local = match &coordinator {
                        Some(key) => {
                            let db = crate::joined_chat::switch::open(state)?;
                            crate::coordinators::control::config(&db, key)?.work
                        }
                        None => Vec::new(),
                    };
                    new_kind_id(
                        json!([state.metadata.server_id, coordinator, params]),
                        &shared,
                        &local,
                    )
                },
                name: wanted.to_string(),
                only: coordinator.is_some(),
                ..Kind::default()
            },
            true,
        ),
    };
    let mut words: Vec<String> = Vec::new();
    if let Some(list) = given("models") {
        let (models, said) = model_list(&agents(state).await?, &list)?;
        kind.models = serde_json::from_value(json!(models)).map_err(|e| bad(e.to_string()))?;
        words.push(said);
    } else if adds {
        return Err(bad(format!(
            "No kind of work is called \"{wanted}\". To add it, name its models too: --models \"<agent> <model> <effort>, <agent> <model> <effort>\"."
        )));
    } else if let Some(key) = &coordinator {
        // The view expands inherited models. A change to a different field must not pin them.
        let db = crate::joined_chat::switch::open(state)?;
        if crate::coordinators::control::kind_row(&db, key, &kind.id)?
            .is_none_or(|row| row.models.is_empty())
        {
            kind.models.clear();
        }
    }
    if ["rename", "when"]
        .iter()
        .any(|key| params.contains_key(*key))
        || params.contains_key("otherProvider")
    {
        if kind.fixed() {
            return Err(bad(
                "The three fixed kinds keep their name and words, and can't skip a provider. Add a kind of your own for that.",
            ));
        }
        if given("rename").is_some() && coordinator.is_some() && !kind.only {
            return Err(bad("A kind of work from Settings gets its name there."));
        }
    }
    if let Some(name) = given("rename") {
        words.push(format!("called \"{name}\""));
        kind.name = name;
    }
    if params.contains_key("when") {
        kind.when = text(params, "when").to_string();
        words.push(if kind.when.is_empty() {
            "clear the condition".to_string()
        } else {
            format!("for: {}", kind.when)
        });
    }
    if let Some(on) = params.get("otherProvider").and_then(Value::as_bool) {
        words.push(if on {
            "another provider than the work".to_string()
        } else {
            "any provider".to_string()
        });
        kind.other_provider = on;
    }
    match text(params, "start") {
        "" => {}
        "first" => {
            words.push("the first with room starts".to_string());
            kind.most_left = false;
        }
        "most-left" => {
            words.push("most left to use starts".to_string());
            kind.most_left = true;
        }
        _ => return Err(bad("--start is first or most-left.")),
    }
    if let Some(wanted) = given("computer") {
        let (id, name) = match key_of(&wanted).as_str() {
            "default" => (String::new(), "the default computer".to_string()),
            "any" | "anyfree" => (
                crate::coordinators::AUTO_COMPUTER.to_string(),
                "any free computer".to_string(),
            ),
            name => view["computers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|row| {
                    row["serverId"] == wanted.as_str()
                        || key_of(row["name"].as_str().unwrap_or_default()) == name
                })
                .map(|row| {
                    let word = |key: &str| row[key].as_str().unwrap_or_default().to_string();
                    (word("serverId"), word("name"))
                })
                .ok_or_else(|| bad(format!("No computer is called \"{wanted}\".")))?,
        };
        words.push(format!("on {name}"));
        kind.computer = id;
    }
    if words.is_empty() {
        return Err(bad(
            "Say what to change: --models, --when, --rename, --other-provider, --start or --computer.",
        ));
    }
    kind.unused = false;
    kind.validate()?;
    let (name, words) = (kind.name.clone(), words.join("; "));
    let verbs = if adds {
        ("Add", "Added")
    } else {
        ("Change", "Changed")
    };
    Ok(planned(
        target(&kind.id),
        json!(kind),
        format!("{} the kind of work \"{name}\" {place}: {words}", verbs.0),
        format!("{} the kind of work \"{name}\" {place}: {words}", verbs.1),
    ))
}

fn carry_on(params: &Map<String, Value>) -> Result<Plan> {
    let on = wanted_on(params)?;
    let what = if on {
        "goes on with the next model in its list"
    } else {
        "waits for you"
    };
    Ok(Plan {
        target: Target::CarryOn {},
        value: json!(on),
        ask: format!("When a thread's model runs out, it {what}"),
        done: format!("When a thread's model runs out, it now {what}"),
        asks_first: true,
    })
}

async fn thread_model(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Plan> {
    let view = settings_view(state, None).await?;
    let kind = kind_in(&view, text(params, "work"))?;
    let (id, work) = match kind["id"].as_str().unwrap_or_default() {
        "hard" => ("focused", "focused work".to_string()),
        id @ ("large" | "simple") => (id, format!("{id} work")),
        id => (
            id,
            format!("\"{}\"", kind["name"].as_str().unwrap_or_default()),
        ),
    };
    let agents = agents(state).await?;
    let target = Target::ThreadModel { work: id.into() };
    let now = target.read(state).await?;
    let current = |key: &str| now[key].as_str().unwrap_or_default().to_string();
    let given = |key: &str| Some(text(params, key).to_string()).filter(|text| !text.is_empty());
    if let Some(list) = given("models") {
        let (mut models, words) = model_list(&agents, &list)?;
        let mut value = models.remove(0);
        if !models.is_empty() {
            value["then"] = json!(models);
        }
        return Ok(Plan {
            target,
            value,
            ask: format!("Use {words} for new threads doing {work}"),
            done: format!("New threads doing {work} now use {words}"),
            asks_first: true,
        });
    }
    if given("agent").is_none() && given("model").is_none() && given("effort").is_none() {
        return Err(bad(
            "Say what to use: --agent, --model or --effort, or --models for a list.",
        ));
    }
    let agent = find_agent(&agents, &given("agent").unwrap_or(current("agent")))?;
    let same_agent = agent["agentId"] == now["agent"];
    let model_name = given("model")
        .or_else(|| same_agent.then(|| current("model")))
        .or_else(|| agent["defaultModel"].as_str().map(str::to_string))
        .unwrap_or_default();
    let model = find_model(agent, &model_name)?;
    let effort = match given("effort") {
        Some(name) => Some(find_effort(model, &name)?),
        None => find_effort(model, &current("effort"))
            .or_else(|_| find_effort(model, model["defaultEffort"].as_str().unwrap_or_default()))
            .ok(),
    };
    let label = model["label"].as_str().unwrap_or_default();
    let name = agent["name"].as_str().unwrap_or_default();
    let at = effort
        .as_ref()
        .map(|(_, label)| format!(" at {label} effort"))
        .unwrap_or_default();
    let mut value = json!({
        "agent": agent["agentId"],
        "model": model["value"],
        "effort": effort.map(|(value, _)| value).unwrap_or_default(),
    });
    // The first model alone changes; the ones after it stay.
    if let Some(then) = now.get("then") {
        value["then"] = then.clone();
    }
    Ok(Plan {
        target,
        value,
        ask: format!("Use {name} {label}{at} for new threads doing {work}"),
        done: format!("New threads doing {work} now use {name} {label}{at}"),
        asks_first: true,
    })
}

async fn low_usage(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Plan> {
    let target = Target::LowUsage {};
    let now = target.read(state).await?;
    let choice = match text(params, "choice") {
        "switch" => "switch",
        "ask" => "ask",
        "wait" | "stay" => "stay",
        _ => return Err(bad("Say switch, ask or wait.")),
    };
    let mut value = json!({ "lowUsage": choice, "otherAgent": now["otherAgent"] });
    let mut what = match choice {
        "switch" => "switch agent".to_string(),
        "ask" => "ask you".to_string(),
        _ => "wait for the reset".to_string(),
    };
    if !text(params, "agent").is_empty() {
        let agents = agents(state).await?;
        let agent = find_agent(&agents, text(params, "agent"))?;
        value["otherAgent"] = agent["agentId"].clone();
        let name = agent["name"].as_str().unwrap_or_default();
        what = if choice == "switch" {
            format!("switch to {name}")
        } else {
            format!("{what}, with {name} as the other agent")
        };
    }
    Ok(Plan {
        target,
        value,
        ask: format!("When an agent runs low, new threads {what}"),
        done: format!("When an agent runs low, new threads now {what}"),
        asks_first: true,
    })
}

async fn agent_default(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Plan> {
    let agents = agents(state).await?;
    let agent = find_agent(&agents, text(params, "agent"))?;
    let name = agent["name"].as_str().unwrap_or_default();
    let family = canonical_model_family(agent["family"].as_str().unwrap_or_default()).to_string();
    let keys = [
        AGENT_DEFAULT_MODELS_SETTING_KEY,
        AGENT_DEFAULT_EFFORTS_SETTING_KEY,
    ]
    .map(str::to_string);
    let target = Target::Settings {
        keys: keys.to_vec(),
    };
    let mut value = target.read(state).await?;
    for key in &keys {
        if !value[key].is_object() {
            value[key] = json!({});
        }
    }
    let [models, efforts] = &keys;
    let words = if params.get("reset").and_then(Value::as_bool) == Some(true) {
        for key in &keys {
            if let Some(map) = value[key].as_object_mut() {
                map.remove(&family);
            }
        }
        format!("New {name} chats start on its own default model")
    } else {
        let saved = |key: &str| value[key][&family].as_str().map(str::to_string);
        let given = |key: &str| Some(text(params, key).to_string()).filter(|t| !t.is_empty());
        if given("model").is_none() && given("effort").is_none() {
            return Err(bad("Say what to start on: --model, --effort or --reset."));
        }
        let model_name = given("model")
            .or_else(|| saved(models))
            .or_else(|| agent["defaultModel"].as_str().map(str::to_string))
            .unwrap_or_default();
        let model = find_model(agent, &model_name)?;
        let effort = match given("effort") {
            Some(effort) => Some(find_effort(model, &effort)?),
            // A new model keeps the saved effort only when it has that level.
            None => saved(efforts).and_then(|effort| find_effort(model, &effort).ok()),
        };
        value[models][&family] = model["value"].clone();
        let at = effort
            .as_ref()
            .map(|(_, label)| format!(" at {label} effort"))
            .unwrap_or_default();
        match effort {
            Some((level, _)) => value[efforts][&family] = json!(level),
            None => {
                if let Some(map) = value[efforts].as_object_mut() {
                    map.remove(&family);
                }
            }
        }
        format!(
            "New {name} chats start on {}{at}",
            model["label"].as_str().unwrap_or_default()
        )
    };
    Ok(Plan {
        target,
        value,
        ask: words.clone(),
        done: words,
        asks_first: false,
    })
}

async fn agent_shown(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Plan> {
    let on = wanted_on(params)?;
    let hud = internal_rpc(
        state,
        "/api/readSidebarHud",
        json!({ "includeAgentRoster": true }),
    )
    .await
    .map_err(bad)?;
    let wanted = key_of(text(params, "agent"));
    let shown = hud["agents"].as_array().cloned().unwrap_or_default();
    let agent = hud["agentRoster"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(&shown)
        .find(|agent| {
            ["agentId", "name"]
                .iter()
                .any(|key| key_of(agent[*key].as_str().unwrap_or_default()) == wanted)
        })
        .ok_or_else(|| bad(format!("No agent \"{}\" here.", text(params, "agent"))))?;
    if !on && shown.len() == 1 && shown[0]["agentId"] == agent["agentId"] {
        return Err(bad("That is the only agent left, so it stays."));
    }
    let name = agent["name"].as_str().unwrap_or_default();
    let verb = if on { "Show" } else { "Hide" };
    Ok(Plan {
        target: Target::AgentShown {
            id: agent["agentId"].as_str().unwrap_or_default().to_string(),
        },
        value: json!(on),
        ask: format!("{verb} {name} in the agent lists"),
        done: format!(
            "{} {name} in the agent lists",
            if on { "Showed" } else { "Hid" }
        ),
        asks_first: false,
    })
}

fn project_open(state: &AppState, params: &Map<String, Value>) -> Result<Plan> {
    let open = wanted_on(params)?;
    let id = text(params, "projectId");
    let db = open_gxserver_database(&state.paths).map_err(|error| bad(error.to_string()))?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = repository.get_project(id)?.ok_or_else(|| {
        bad(format!(
            "No project \"{id}\" here. `ghostex projects --all` lists their ids."
        ))
    })?;
    let name = project["name"].as_str().unwrap_or(id);
    Ok(Plan {
        target: Target::ProjectOpen { id: id.to_string() },
        value: json!(open),
        ask: if open {
            format!("Put {name} back in the sidebar")
        } else {
            format!("Close {name}")
        },
        done: if open {
            format!("Put {name} back in the sidebar")
        } else {
            format!("Closed {name}. It is in Recent Projects")
        },
        asks_first: false,
    })
}

/// A Space by its id or name.
fn space_id(document: &Value, name: &str) -> Result<String> {
    let spaces = document["spaces"].as_object().cloned().unwrap_or_default();
    let wanted = name.trim().to_lowercase();
    spaces
        .iter()
        .find(|(id, space)| {
            id.to_lowercase() == wanted
                || space["name"].as_str().unwrap_or_default().to_lowercase() == wanted
        })
        .map(|(id, _)| id.clone())
        .ok_or_else(|| {
            bad(format!(
                "No Space is called \"{name}\". `ghostex spaces` lists them."
            ))
        })
}

async fn space(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Plan> {
    if !crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths) {
        return Err(bad(
            "Spaces are off. The user turns them on in Settings; `ghostex settings set sidebarSpacesEnabled true` does it too.",
        ));
    }
    let target = Target::Spaces {};
    let mut document = target.read(state).await?;
    let name = text(params, "name");
    let to = text(params, "to");
    let words = match text(params, "action") {
        "create" => {
            if name.is_empty() {
                return Err(bad("Give the new Space a name."));
            }
            if space_id(&document, name).is_ok() {
                return Err(bad(format!("There is already a Space called \"{name}\".")));
            }
            let most = crate::sidebar_spaces::MAX_SPACES;
            if document["spaces"].as_object().map_or(0, Map::len) >= most {
                return Err(bad(format!("There can be at most {most} Spaces.")));
            }
            let id = format!("space-{}", uuid::Uuid::new_v4());
            document["spaces"][&id] = json!({ "spaceId": id, "name": name });
            if let Some(order) = document["order"].as_array_mut() {
                order.push(json!(id));
            }
            format!("Made the Space {name}")
        }
        "rename" => {
            let id = space_id(&document, name)?;
            if to.is_empty() {
                return Err(bad("Give the Space its new name."));
            }
            document["spaces"][&id]["name"] = json!(to);
            format!("Renamed the Space {name} to {to}")
        }
        "delete" => {
            let id = space_id(&document, name)?;
            if let Some(spaces) = document["spaces"].as_object_mut() {
                spaces.remove(&id);
            }
            if let Some(order) = document["order"].as_array_mut() {
                order.retain(|entry| *entry != id.as_str());
            }
            format!("Deleted the Space {name}. Its projects stay")
        }
        action @ ("add" | "remove") => {
            let project_id = text(params, "projectId");
            let id = space_id(&document, name)?;
            let project = {
                let db =
                    open_gxserver_database(&state.paths).map_err(|error| bad(error.to_string()))?;
                let project = DomainRepository::new(&db, state.metadata.server_id.as_str())
                    .get_project(project_id)?
                    .ok_or_else(|| {
                        bad(format!(
                            "No project \"{project_id}\" here. `ghostex projects` lists their ids."
                        ))
                    })?;
                let groups =
                    crate::sidebar_project_collections::read_sidebar_project_collections(&db)?;
                let grouped =
                    groups["collections"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .any(|(_, group)| {
                            group["projectIds"]
                                .as_array()
                                .is_some_and(|ids| ids.iter().any(|id| *id == project_id))
                        });
                if grouped {
                    return Err(bad("That project is in a group, and a group moves as one. The user can move it in the sidebar."));
                }
                project["name"].as_str().unwrap_or(project_id).to_string()
            };
            for space in document["spaces"]
                .as_object_mut()
                .into_iter()
                .flat_map(|spaces| spaces.values_mut())
            {
                let this = space["spaceId"] == id.as_str();
                if let Some(members) = space["memberProjectIds"].as_array_mut() {
                    if this || action == "add" {
                        members.retain(|member| *member != project_id);
                    }
                    if this && action == "add" {
                        members.push(json!(project_id));
                    }
                }
            }
            if action == "add" {
                format!("Moved {project} to the Space {name}")
            } else {
                format!("Took {project} out of the Space {name}")
            }
        }
        _ => return Err(bad("Say create, rename, delete, add or remove.")),
    };
    Ok(Plan {
        target,
        value: document,
        ask: words.clone(),
        done: words,
        asks_first: false,
    })
}

fn computer_name(params: &Map<String, Value>) -> Plan {
    let name =
        ghostex_gx_core::computer_short_names::clean_computer_short_name(text(params, "name"));
    let words = if name.is_empty() {
        "Went back to this computer's own short name".to_string()
    } else {
        format!("Named this computer {name}")
    };
    Plan {
        target: Target::ComputerName {},
        value: if name.is_empty() {
            Value::Null
        } else {
            json!(name)
        },
        ask: words.clone(),
        done: words,
        asks_first: false,
    }
}

fn computer_icon(params: &Map<String, Value>) -> Result<Plan> {
    let wanted = text(params, "icon");
    let (value, words) = if wanted.is_empty() || wanted == "default" {
        (
            Value::Null,
            "Went back to this computer's own icon".to_string(),
        )
    } else {
        let icon = ghostex_gx_core::computer_icons::computer_icon(wanted).ok_or_else(|| {
            bad(format!(
                "No icon is called \"{wanted}\". `ghostex computers icon` lists them."
            ))
        })?;
        (
            json!(icon.id),
            format!("Gave this computer the {} icon", icon.label),
        )
    };
    Ok(Plan {
        target: Target::ComputerIcon {},
        value,
        ask: words.clone(),
        done: words,
        asks_first: false,
    })
}

/// The change `params` asks for (`control` names the kind).
pub(super) async fn plan(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Plan> {
    match text(params, "control") {
        "feature" => feature(state, params),
        "threadModel" => thread_model(state, params).await,
        "caseModels" => case_models(state, params).await,
        "workKind" => work_kind(state, params).await,
        "carryOn" => carry_on(params),
        "lowUsage" => low_usage(state, params).await,
        "agentDefault" => agent_default(state, params).await,
        "agentShown" => agent_shown(state, params).await,
        "projectOpen" => project_open(state, params),
        "space" => space(state, params).await,
        "computerName" => Ok(computer_name(params)),
        "computerIcon" => computer_icon(params),
        other => Err(bad(format!("Ghostex has no control called \"{other}\"."))),
    }
}
