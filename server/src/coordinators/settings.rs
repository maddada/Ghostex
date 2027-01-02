//! Settings > Coordinators: the one setup every coordinator shares (which agent, model and effort
//! take large, focused and simple work, what happens when usage runs low and the
//! computers threads may run on), the lineup the page offers, and the list of coordinators with
//! whether each follows the newest rules. gxserver keeps the setup where the setup interview kept
//! the user's default (setup.rs, synced as `coordinator/setup/defaults`), so every client, `start-thread`
//! and `setup show` read one copy.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! The user answered the coordinator playbook page: Q401 "A Coordinators page in Settings, under Agents and accounts"; Q402 its rows are Thread models (agent, model and effort for large, focused and simple work), When usage runs low (switch agent, ask me or wait), which computers threads may run on, the playbook, effort level, board and Quiet View rows moved from the Chat page, and the list of coordinators showing whether each follows the newest rules; Q403 "One setup for every coordinator; one differs only when you tell it to ('Use Codex for this project' stays a note on that coordinator)"; Q404 a new coordinator does no setup steps: one line naming the models it uses and where to change them, then the user's request; Q405 How coordinators work stays a link on the page, never pushed into Needs you, and the feature ideas step is gone. Supersedes the 2026-11-26 decision in setup.rs that kept the answers in each coordinator's memory and changed them only by redoing the interview ("No Settings page"). (The weekly cap was removed on 2026-12-24 at the user's request: server/src/ghostex_cli/coordinator/thread_account.rs.)
//! SEE-ALSO: server/src/coordinators/setup_lineup.rs (the lineup and picks), server/src/ghostex_cli/coordinator/threads.rs (`start-thread --work`), apps/desktop/src/app/window/settings_modal/tabs/coordinators.rs (the page), packages/settings-catalog/src/pages/coordinators.rs (its search rows).

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::kinds::{self, Kind};
use super::records::{
    list_coordinators, now_iso, read_coordinator, sql_error, write_coordinator,
    CoordinatorMemoryNote, SessionKey,
};
use super::setup_lineup::{
    find_agent, lineup, low_usage_rule, matched_work, playbook_setup, rule_for, setup_from_json,
    setup_from_notes, setup_notes, Agent, Model, Pick, Setup, KINDS, LOW_USAGE_AT_FIRST,
};
use super::{set_setup_default, setup_default, SETUP_NOTE_PREFIX};
use crate::domain::{DomainRepository, DomainStateError};
use crate::free_computers::rules::{ComputerRules, Rule};

pub const COORDINATOR_SETTINGS_ENDPOINTS: &[&str] = &[
    "/api/readCoordinatorSettings",
    "/api/readCoordinatorShape",
    "/api/setCoordinatorSettings",
    "/api/tellCoordinatorReread",
];

/// The When usage runs low choices the page offers, in its order.
pub const LOW_USAGE_CHOICES: [&str; 3] = ["switch", "ask", "stay"];

/// The note a coordinator kept once it had offered the old setup interview.
const SETUP_OFFERED_PREFIX: &str = "Setup offered:";

/// Set once every coordinator's old setup notes were moved into the shared setup.
const MIGRATED_KEY: &str = "coordinatorSetupSharedMigration";

/// `{ "<projectId>:<sessionId>": "<time>" }`: coordinators whose first reply line was handed out
/// (or that existed before it), so `status` prints it only for a new coordinator's first reply.
const HELLO_KEY: &str = "coordinatorFirstReplyLines";

/// The message Tell it to re-read sends.
pub const TELL_REREAD_MESSAGE: &str = "Your playbook changed since you last read it: run `ghostex coordinator guide --changes` now and follow it from here on.";

fn read_json(db: &Connection, key: &str) -> Result<Option<Value>, DomainStateError> {
    Ok(db
        .query_row("SELECT value FROM metadata WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(sql_error)?
        .and_then(|text| serde_json::from_str(&text).ok()))
}

fn write_json(db: &Connection, key: &str, value: &Value) -> Result<(), DomainStateError> {
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![key, value.to_string(), now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// The agents this computer can start threads on, with their current models.
pub(crate) fn agents_here(
    repository: &DomainRepository<'_>,
) -> Result<Vec<Agent>, DomainStateError> {
    let projects = repository.list_projects_without_session_history()?;
    let hud = crate::sidebar_hud::read_sidebar_hud(&projects, None);
    let paths = crate::paths::get_gxserver_paths(None);
    Ok(lineup(&super::coordinator_options_from_hud(&hud, &paths)))
}

/// The setup before the user changes anything: Claude (else the first agent) on its main model,
/// at High, Medium and Low effort for large, focused and simple work.
fn base_setup(agents: &[Agent]) -> Setup {
    let main = agents
        .iter()
        .find(|agent| agent.family == "claude")
        .or_else(|| agents.first());
    let own = main.map(|agent| {
        (
            agent.id.clone(),
            agent
                .main_model()
                .map(|model| model.value.clone())
                .unwrap_or_default(),
        )
    });
    playbook_setup(agents, &own)
}

/// The shared setup in effect, and whether the user (or the migration) saved one.
pub(crate) fn shared_setup(
    db: &Connection,
    agents: &[Agent],
) -> Result<(Setup, Option<Value>), DomainStateError> {
    let base = base_setup(agents);
    Ok(match setup_default(db)? {
        Some(stored) => (setup_from_json(&stored, agents, &base), Some(stored)),
        None => (base, None),
    })
}

/// [`shared_setup`] with each thread pick as saved, not on the newer version it starts on, for
/// the paths that save the setup again or copy it to another computer (agent_model_follow.rs).
pub(crate) fn shared_setup_as_saved(
    db: &Connection,
    agents: &[Agent],
) -> Result<(Setup, Option<Value>), DomainStateError> {
    let base = base_setup(agents);
    Ok(match setup_default(db)? {
        Some(stored) => (
            super::setup_lineup::setup_from_json_as_saved(&stored, agents, &base),
            Some(stored),
        ),
        None => (base, None),
    })
}

/// This computer and the connected ones agents may use: `(server id, name)`, this one first.
fn known_computers() -> Vec<(String, String)> {
    let own = crate::ghostex_cli::rpc::local_gxserver_server_id().unwrap_or_default();
    let mut known = vec![(own, crate::connected_computers::this_computer_name())];
    known.extend(connected_for_agents());
    known
}

/// The connected computers agents here may use, by server id and name.
fn connected_for_agents() -> Vec<(String, String)> {
    crate::connected_computers::list()
        .into_iter()
        .filter(|computer| {
            computer.agent_access && computer.waiting.is_none() && !computer.name.is_empty()
        })
        .map(|computer| (computer.server_id, computer.name))
        .collect()
}

/// Each computer with when agents may start work there. `allowed` is what an older page's
/// switches show. A computer with a rule that isn't connected now is listed too (`offline`), so
/// its rule can be seen and changed.
pub(super) fn computers_view(setup: &Setup, own_id: &str) -> Vec<Value> {
    let mut known = known_computers();
    known[0].0 = own_id.to_string();
    computer_rows(&setup.rules, &known)
}

/// `known`: this computer first, then the connected ones, by server id and name.
fn computer_rows(rules: &ComputerRules, known: &[(String, String)]) -> Vec<Value> {
    let mut rows: Vec<Value> = known
        .iter()
        .enumerate()
        .map(|(index, (id, name))| {
            let rule = rules.rule(id, name, index == 0);
            json!({
                "name": name,
                "local": index == 0,
                "serverId": id,
                "allowed": rule != Rule::Never,
                "rule": rule.word(),
            })
        })
        .collect();
    for (id, (name, rule)) in &rules.by_id {
        if rows.iter().any(|row| row["serverId"] == json!(id)) {
            continue;
        }
        rows.push(json!({
            "name": name,
            "local": false,
            "serverId": id,
            "allowed": *rule != Rule::Never,
            "rule": rule.word(),
            "offline": true,
        }));
    }
    rows
}

/// The rules saved in the shared setup, for the start checks and the background watch, which
/// need nothing of the agents' lineup.
pub(crate) fn saved_computer_rules(db: &Connection) -> Result<ComputerRules, DomainStateError> {
    let Some(stored) = super::synced_setup_default(db)? else {
        return Ok(ComputerRules::default());
    };
    let older = stored["computers"].as_array().map(|list| {
        list.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    });
    let rules = ComputerRules::from_setup(&stored, older.as_ref());
    if stored.get("computerRules").is_some_and(|rows| {
        rows.as_object()
            .is_none_or(|rows| rows.len() != rules.by_id.len())
    }) || stored
        .get("unlistedComputers")
        .is_some_and(|rule| rule.as_str().and_then(Rule::from_word).is_none())
    {
        return Err(DomainStateError::bad_request(
            "Could not read the saved computer rules.",
        ));
    }
    Ok(rules)
}

fn models_view(models: &[Model]) -> Vec<Value> {
    models
        .iter()
        .map(|model| {
            json!({
                "value": model.value,
                "label": model.label,
                "defaultEffort": model.default_effort,
                "efforts": model.efforts.iter().map(|(value, label)| json!({ "value": value, "label": label })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

pub(super) fn lineup_view(agents: &[Agent], thread_rules: bool) -> Vec<Value> {
    agents
        .iter()
        .map(|agent| {
            // CDXC:Coordinators 2026-12-20 WHY: #1907. Thread rules resolve explicit
            // Codex picks against all_models (Agent::model). The setup shortlist
            // groups GPT tiers together, so a newer Astra hides a runnable Sol.
            let models = if thread_rules && agent.family == "codex" {
                &agent.all_models
            } else {
                &agent.models
            };
            json!({
                "agentId": agent.id,
                "name": agent.name,
                "family": agent.family,
                "icon": agent.icon,
                "defaultModel": agent.main_model().map(|model| model.value.clone()),
                "models": models_view(models),
            })
        })
        .collect()
}

/// The setup as the page and `start-thread` read it.
pub(crate) fn setup_view(setup: &Setup, stored: Option<&Value>) -> Value {
    let mut view = setup.to_json();
    // Phone apps before 14.2 still show the weekly cap's row, which was removed on 2026-12-24
    // (ghostex_cli/coordinator/thread_account.rs): they read "No cap" and a pick changes nothing.
    view["weeklyCap"] = Value::Null;
    view["saved"] = json!(stored.is_some());
    view["firstReplyLine"] = json!(first_reply_line(setup));
    // Every kind of work in one shape (kinds.rs), the fixed ones first: what the rows are drawn
    // from.
    view["allKinds"] = json!(setup.all_kinds());
    view
}

/// "Claude Opus 5.5" for a pick, or the agent alone when it starts on its own model.
fn runs_on(pick: &Pick) -> String {
    let agent = pick
        .agent_label
        .strip_suffix(" CLI")
        .unwrap_or(&pick.agent_label);
    if pick.model_label.is_empty() {
        agent.to_string()
    } else {
        format!("{agent} {}", pick.model_label)
    }
}

/// The line a new coordinator starts its first reply with, written from the shared setup.
///
/// CDXC:Coordinators 2026-12-04 DECISION:
/// User (Q404 "One-line hello"): no setup steps; one line naming the models threads use and where to change them, then the user's request. Ghostex writes it, so the coordinator reads nothing extra for it.
pub(crate) fn first_reply_line(setup: &Setup) -> String {
    let kinds = ["large", "focused", "simple"];
    // Per model, its efforts in order, each with the kinds of work that use it.
    let mut groups: Vec<(String, Vec<(String, Vec<&str>)>)> = Vec::new();
    for (pick, kind) in setup.work.iter().zip(kinds) {
        let model = runs_on(pick);
        if groups.last().is_none_or(|(last, _)| *last != model) {
            groups.push((model, Vec::new()));
        }
        let efforts = &mut groups.last_mut().expect("pushed above").1;
        match efforts.last_mut() {
            Some((effort, kinds)) if *effort == pick.effort_label => kinds.push(kind),
            _ => efforts.push((pick.effort_label.clone(), vec![kind])),
        }
    }
    let and = |items: Vec<String>| match items.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    // "Claude Opus 5.5 at High for large and focused work, Low for simple work".
    let phrases: Vec<String> = groups
        .into_iter()
        .map(|(model, efforts)| {
            let parts: Vec<String> = efforts
                .into_iter()
                .map(|(effort, kinds)| {
                    let work = format!(
                        "{} work",
                        and(kinds.iter().map(|kind| kind.to_string()).collect())
                    );
                    if effort.is_empty() {
                        format!("for {work}")
                    } else {
                        format!("{effort} for {work}")
                    }
                })
                .collect();
            let joiner = if parts[0].starts_with("for ") {
                ""
            } else {
                "at "
            };
            format!("{model} {joiner}{}", parts.join(", "))
        })
        .collect();
    let list = match phrases.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    };
    format!("Hi, I'm the coordinator for this project. Tell me what you want done: I hand the work to agents, follow them and bring back the results.\n\nThreads use {list}. Change this in Settings › Coordinators.")
}

/// Every coordinator with its project and whether it follows the newest rules.
fn coordinators_view(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Result<Vec<Value>, DomainStateError> {
    let mut rows = Vec::new();
    for coordinator in list_coordinators(db)? {
        let Some(session) =
            repository.get_session(&coordinator.project_id, &coordinator.session_id)?
        else {
            continue;
        };
        let project = repository
            .get_project(&coordinator.project_id)?
            .and_then(|project| {
                project
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        rows.push(json!({
            "projectId": coordinator.project_id,
            "sessionId": coordinator.session_id,
            "title": super::session_title_of(&session),
            "project": project,
            "rules": super::guide_read_state(db, repository, &coordinator.key())?,
            "version": super::coordinator_release(db, &coordinator.key()).to_string(),
        }));
    }
    Ok(rows)
}

fn read_view(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinator: Option<&SessionKey>,
) -> Result<Value, DomainStateError> {
    let agents = agents_here(repository)?;
    let (setup, stored) = setup_for(db, &agents, coordinator)?;
    Ok(json!({
        "setup": setup_view(&setup, stored.as_ref()),
        "agents": lineup_view(&agents, false),
        "lowUsageChoices": LOW_USAGE_CHOICES,
        "computers": computers_view(&setup, &repository.server_id),
        "awayAfterMinutes": setup
            .rules
            .away_after_minutes
            .unwrap_or(crate::free_computers::rules::DEFAULT_AWAY_AFTER_MINUTES),
        "keepFree": {
            "memoryGb": setup
                .rules
                .keep_memory_gb
                .unwrap_or(crate::free_computers::rules::DEFAULT_KEEP_MEMORY_GB),
            "storageGb": setup
                .rules
                .keep_storage_gb
                .unwrap_or(crate::free_computers::rules::DEFAULT_KEEP_STORAGE_GB),
        },
        "coordinators": coordinators_view(db, repository)?,
        "flowPageSeen": super::flow_page_seen(db)?.is_some(),
        // No `useCoordinatorV2`: every new coordinator is v2 (versions.rs), and a phone hides its
        // "Use Coordinator v2" row when the field is missing.
        // "Continue worker threads after Ghostex closes", a settings-file key the phone shows and
        // saves with `updateSettingsPatch` (W541).
        "continueWorkersAfterRestart": super::continue_workers_after_restart(
            &crate::paths::get_gxserver_paths(None)
        ),
        // "Close finished workers", the same way.
        "closeFinishedWorkers": super::closes_finished_workers(
            &crate::paths::get_gxserver_paths(None)
        ),
    }))
}

/// `/api/readCoordinatorShape`: only what decides which rows the page has. The desktop asks it by
/// itself before the page was ever opened, so it reads no agent, model or coordinator, and names no
/// computer.
fn shape(db: &Connection, own_id: &str) -> Result<Value, DomainStateError> {
    let stored = setup_default(db)?;
    // A Mac starts a program to learn its own name, and neither number needs it.
    let mut known = vec![(own_id.to_string(), String::new())];
    known.extend(connected_for_agents());
    Ok(shape_of(
        stored.as_ref(),
        &computer_rows(&saved_computer_rules(db)?, &known),
    ))
}

fn shape_of(stored: Option<&Value>, computers: &[Value]) -> Value {
    let low = stored.and_then(|stored| stored["lowUsage"]["choice"].as_str());
    json!({
        "computers": computers.len(),
        "waitsForAway": computers.iter().any(|row| row["rule"] == Rule::WhenAway.word()),
        "switchesAgent": low.unwrap_or(LOW_USAGE_AT_FIRST) == "switch",
    })
}

/// Saves `setup` as the shared setup, keeping what the page does not change (the
/// accounts the old interview named).
fn save(db: &Connection, setup: &mut Setup) -> Result<(), DomainStateError> {
    if setup.low != "own" {
        setup.rule = rule_for(
            &setup.low,
            &setup.main_label(),
            setup.other.as_ref(),
            &setup.other_work,
        );
    }
    set_setup_default(db, Some(&setup.to_json()))
}

/// The model `work` names, on this computer's lineup: `current` with the agent, model and effort
/// it says instead.
fn wanted_pick(
    agents: &[Agent],
    current: &Pick,
    work: &Value,
    usual_effort: &str,
) -> Result<Pick, DomainStateError> {
    let agent_id = work["agent"].as_str().unwrap_or(&current.agent);
    let agent = find_agent(agents, agent_id).ok_or_else(|| {
        DomainStateError::bad_request(format!("No agent \"{agent_id}\" can start threads here."))
    })?;
    let agent_changed = agent.id != current.agent;
    let model = match work["model"].as_str() {
        Some(model) => agent.model(model),
        None if agent_changed => agent.main_model(),
        None => agent.model(&current.model).or_else(|| agent.main_model()),
    };
    let effort = work["effort"]
        .as_str()
        .map(str::to_string)
        .or_else(|| (!agent_changed).then(|| current.effort.clone()))
        .filter(|effort| !effort.is_empty())
        .unwrap_or_else(|| usual_effort.to_string());
    Ok(Pick::of(agent, model, Some(&effort)))
}

/// One change of a kind of work's models: the model at `at` (the first without it, one past the
/// last adds one), `remove` to take it out, `moveTo` to put it at another place, or `list` for all
/// of them.
fn change_work(setup: &mut Setup, agents: &[Agent], work: &Value) -> Result<(), DomainStateError> {
    let bad = |message: &str| Err(DomainStateError::bad_request(message));
    let wanted = work["kind"].as_str().unwrap_or_default();
    let Some(mut kind) = setup.kind_called(wanted).filter(|_| !wanted.is_empty()) else {
        return bad("work.kind is large, focused, simple or one of the user's own kinds.");
    };
    let usual_effort = kinds::fixed_index(&kind.id).map_or("high", |index| KINDS[index].3);
    let mut models = kind.models.clone();
    let usual = models.first().cloned().unwrap_or_default();
    if let Some(list) = work.get("list") {
        let Some(list) = list.as_array().filter(|list| !list.is_empty()) else {
            return bad("work.list is one model or more.");
        };
        models = list
            .iter()
            .map(|wanted| wanted_pick(agents, &usual, wanted, usual_effort))
            .collect::<Result<_, _>>()?;
    } else {
        let place = |key: &str| work[key].as_u64().and_then(|at| usize::try_from(at).ok());
        let at = if work["at"].is_null() {
            Some(0)
        } else {
            place("at")
        };
        let Some(at) = at.filter(|at| *at <= models.len()) else {
            return bad("That model is no longer in the list.");
        };
        if work["remove"] == true {
            if at == models.len() {
                return bad("That model is no longer in the list.");
            }
            if models.len() == 1 {
                return bad("A kind of work needs at least one model.");
            }
            models.remove(at);
        } else if !work["moveTo"].is_null() {
            let to = place("moveTo").filter(|to| *to < models.len() && at < models.len());
            let Some(to) = to else {
                return bad("That model is no longer in the list.");
            };
            let moved = models.remove(at);
            models.insert(to, moved);
        } else if let Some(current) = models.get(at).cloned() {
            models[at] = wanted_pick(agents, &current, work, usual_effort)?;
        } else {
            models.push(wanted_pick(agents, &usual, work, usual_effort)?);
        }
    }
    kind.models = models;
    kind.validate()?;
    setup.set_kind(kind);
    Ok(())
}

/// Changes what `kind` names of one kind of work, by its `id`, or adds one without an `id`;
/// answers its id. `models` is the whole list.
fn change_kind(
    setup: &mut Setup,
    agents: &[Agent],
    kind: &Value,
) -> Result<String, DomainStateError> {
    let bad = |message: &str| Err(DomainStateError::bad_request(message));
    let text = |key: &str| kind[key].as_str().map(|text| text.trim().to_string());
    let id = text("id").unwrap_or_default();
    let mut next = match setup.kind_called(&id).filter(|_| !id.is_empty()) {
        Some(kind) => kind,
        // An undone Remove brings its id along.
        None if id.is_empty() || kind["restore"] == true => Kind {
            id: if id.is_empty() { kinds::new_id() } else { id },
            models: setup.models(1).into_iter().take(1).collect(),
            ..Kind::default()
        },
        None => return bad("That kind of work is no longer in Settings."),
    };
    let fixed = next.fixed();
    if fixed
        && ["name", "when", "otherProvider"]
            .iter()
            .any(|key| kind.get(*key).is_some())
    {
        return bad("The three fixed kinds keep their name. Only an own kind has a \"when\" and can skip a provider.");
    }
    if let Some(name) = text("name") {
        next.name = name;
    }
    if let Some(when) = text("when") {
        next.when = when;
    }
    if let Some(on) = kind["otherProvider"].as_bool() {
        next.other_provider = on;
    }
    if let Some(on) = kind["mostLeft"].as_bool() {
        next.most_left = on;
    }
    if let Some(computer) = text("computer") {
        next.computer = computer;
    }
    if let Some(list) = kind.get("models") {
        let Some(list) = list.as_array().filter(|list| !list.is_empty()) else {
            return bad("A kind of work needs at least one model.");
        };
        let usual = next.models.first().cloned().unwrap_or_default();
        next.models = list
            .iter()
            .map(|wanted| {
                // A full row is sent even when only its name changed. A saved model can
                // temporarily disappear from the local catalog without becoming the default.
                if let Some(saved) = next.models.iter().find(|saved| {
                    wanted["agent"] == saved.agent
                        && wanted["model"] == saved.model
                        && wanted["effort"].as_str().unwrap_or_default() == saved.effort
                }) {
                    return Ok(saved.clone());
                }
                let pick = wanted_pick(agents, &usual, wanted, "high")?;
                if let Some(model) = wanted["model"]
                    .as_str()
                    .filter(|m| !m.is_empty() && pick.model.is_empty())
                {
                    return Err(DomainStateError::bad_request(format!(
                        "Model {model} is not available for {} here.",
                        pick.agent
                    )));
                }
                Ok(pick)
            })
            .collect::<Result<_, _>>()?;
    }
    next.validate()?;
    let id = next.id.clone();
    let at = kind["at"].as_u64().and_then(|at| usize::try_from(at).ok());
    match at.filter(|at| !fixed && *at < setup.kinds.len() && setup.kind(&id).is_none()) {
        Some(at) => setup.kinds.insert(at, next),
        None => setup.set_kind(next),
    }
    kinds::validate_list(&setup.kinds, false)?;
    Ok(id)
}

/// One change from the page: `{ work: { kind, at?, agent?, model?, effort? } }` (and the rest
/// [`change_work`] takes), `{ kind: { id?, … } }` ([`change_kind`]), `{ removeKind }`, `{ carryOn }`, `{ lowUsage }`, `{ otherAgent }`,
/// `{ computer: { serverId or name, rule } }` (an older page sends `{ name, allowed }`),
/// `{ awayAfterMinutes }` or `{ keepFree: { memoryGb, storageGb } }`. Answers the id of the kind
/// of work it changed or added.
pub(super) fn apply_change(
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Option<String>, DomainStateError> {
    let agents = agents_here(repository)?;
    let (mut setup, _) = shared_setup_as_saved(db, &agents)?;
    let mut kind_id = None;
    if let Some(work) = params.get("work") {
        change_work(&mut setup, &agents, work)?;
    }
    if let Some(kind) = params.get("kind") {
        kind_id = Some(change_kind(&mut setup, &agents, kind)?);
    }
    if let Some(id) = params.get("removeKind").and_then(Value::as_str) {
        let before = setup.kinds.len();
        setup.kinds.retain(|kind| kind.id != id);
        if setup.kinds.len() == before {
            return Err(DomainStateError::bad_request(
                "That kind of work is no longer in Settings.",
            ));
        }
    }
    if let Some(on) = params.get("carryOn") {
        setup.carry_on = on
            .as_bool()
            .ok_or_else(|| DomainStateError::bad_request("carryOn is true or false."))?;
    }
    if let Some(choice) = params.get("lowUsage").and_then(Value::as_str) {
        if !LOW_USAGE_CHOICES.contains(&choice) {
            return Err(DomainStateError::bad_request(
                "lowUsage is switch, ask or stay.",
            ));
        }
        setup.low = choice.to_string();
    }
    if let Some(other) = params.get("otherAgent").and_then(Value::as_str) {
        let agent = find_agent(&agents, other).ok_or_else(|| {
            DomainStateError::bad_request(format!("No agent \"{other}\" can start threads here."))
        })?;
        setup.other = Some(agent.clone());
        setup.other_work = matched_work(agent);
    } else if params.get("otherAgent").is_some_and(Value::is_null) {
        // An undo back to when no other agent was picked.
        setup.other = None;
        setup.other_work = Vec::new();
    }
    if let Some(computer) = params.get("computer") {
        // `rule` from this version's page and CLI; `allowed` from an older page's switch.
        let known: Vec<(String, String)> = computers_view(&setup, &repository.server_id)
            .iter()
            .filter_map(|row| {
                Some((
                    row["serverId"].as_str()?.to_string(),
                    row["name"].as_str()?.to_string(),
                ))
            })
            .collect();
        let wanted = |key: &str| computer[key].as_str().unwrap_or_default().trim();
        let (id, name) = known
            .iter()
            .find(|(id, name)| {
                if wanted("serverId").is_empty() {
                    name == wanted("name")
                } else {
                    id == wanted("serverId")
                }
            })
            .cloned()
            .ok_or_else(|| {
                DomainStateError::bad_request("That computer isn't connected to this one.")
            })?;
        let host = id == repository.server_id;
        let rule = match (computer["rule"].as_str(), computer["allowed"].as_bool()) {
            (Some(rule), _) => Rule::from_word(rule).ok_or_else(|| {
                DomainStateError::bad_request("computer.rule is always, away or never.")
            })?,
            (None, Some(false)) => Rule::Never,
            // Switched back on from an older page: the rule it would have by itself.
            (None, _) if host => Rule::Always,
            (None, _) => Rule::WhenAway,
        };
        setup
            .rules
            .set(&id, &name, rule, &known, &repository.server_id);
        setup.computers = setup.rules.older_list(&known);
    }
    if let Some(minutes) = params.get("awayAfterMinutes") {
        setup.rules.away_after_minutes = Some(
            minutes
                .as_u64()
                .filter(|minutes| (1..=24 * 60).contains(minutes))
                .ok_or_else(|| {
                    DomainStateError::bad_request("awayAfterMinutes is 1 to 1440 minutes.")
                })?,
        );
    }
    if let Some(keep) = params.get("keepFree") {
        for (key, most) in [("memoryGb", 1024), ("storageGb", 10_000)] {
            let Some(value) = keep.get(key) else { continue };
            let value = value.as_u64().filter(|gb| *gb <= most).ok_or_else(|| {
                DomainStateError::bad_request(format!("keepFree.{key} is 0 to {most} GB."))
            })?;
            match key {
                "memoryGb" => setup.rules.keep_memory_gb = Some(value),
                _ => setup.rules.keep_storage_gb = Some(value),
            }
        }
    }
    save(db, &mut setup)?;
    Ok(kind_id)
}

/// The setup one coordinator's threads use: the shared one with what its Control panel has instead
/// (control.rs). [`shared_setup`] for a session that isn't a coordinator or has changed nothing.
pub(crate) fn setup_for(
    db: &Connection,
    agents: &[Agent],
    coordinator: Option<&SessionKey>,
) -> Result<(Setup, Option<Value>), DomainStateError> {
    let (setup, stored) = shared_setup(db, agents)?;
    let own = match coordinator {
        Some(key) if !key.1.is_empty() => super::control::config(db, key)?,
        _ => return Ok((setup, stored)),
    };
    Ok((own.over(setup, agents, true), stored))
}

/// `/api/readCoordinatorSettings` `{}` answers `{ setup, agents, lowUsageChoices, computers,
/// coordinators, flowPageSeen }` (`{ flowPage: true }` also writes the How
/// coordinators work page and adds `flowPagePath`; `{ allModels: true }` adds each agent's full
/// `allModels`; `{ coordinator: { projectId, sessionId } }` answers the `setup` and `computers`
/// that coordinator uses); `/api/setCoordinatorSettings` takes one change (see
/// [`apply_change`]) and answers the same. `/api/readCoordinatorShape` is [`shape`]. `/api/tellCoordinatorReread` is routed with the chat
/// queue (server/route_http/sessions.rs), which [`tell_coordinator_reread`] checks for.
pub fn handle_coordinator_settings_endpoint(
    endpoint_path: &str,
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    own: bool,
) -> Result<Value, DomainStateError> {
    if endpoint_path == "/api/readCoordinatorShape" {
        return shape(db, &repository.server_id);
    }
    let mut kind_id = None;
    if endpoint_path == "/api/setCoordinatorSettings" {
        // CDXC:FreeComputers 2026-12-23 WHY: the rules say where agents may start work, so an agent that could change them would not be held by them.
        if !own
            && ["computer", "awayAfterMinutes", "keepFree"]
                .iter()
                .any(|key| params.contains_key(*key))
        {
            return Err(DomainStateError {
                code: "forbidden",
                message: "Only the user can change when agents may start work on a computer, in Settings > Coordinators > Where threads run (`ghostex settings open --tab coordinators`).".into(),
            });
        }
        kind_id = apply_change(db, repository, params)?;
    }
    let coordinator = params.get("coordinator").map(|key| {
        let text = |name: &str| key[name].as_str().unwrap_or_default().to_string();
        (text("projectId"), text("sessionId"))
    });
    let mut view = read_view(db, repository, coordinator.as_ref())?;
    if let Some(id) = kind_id {
        view["kindId"] = json!(id);
    }
    if params.get("flowPage").and_then(Value::as_bool) == Some(true) {
        view["flowPagePath"] = json!(write_flow_page()?);
    }
    // What a pick may name (`Agent::model`), beside the shortlist in `models`.
    if params.get("allModels").and_then(Value::as_bool) == Some(true) {
        for agent in agents_here(repository)? {
            let row = view["agents"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .find(|row| row["agentId"] == agent.id.as_str());
            if let Some(row) = row {
                row["allModels"] = json!(models_view(&agent.all_models));
            }
        }
    }
    Ok(view)
}

/// Writes the How coordinators work page Ghostex ships where `ghostex coordinator setup explain`
/// keeps it, for the Coordinators page's Open to show in the browser; answers its path.
fn write_flow_page() -> Result<String, DomainStateError> {
    let path = super::coordinator_flow_page_file(&crate::ghostex_cli::rpc::gxserver_root());
    let failed = |error: std::io::Error| {
        DomainStateError::bad_request(format!("Could not write {}: {error}", path.display()))
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    if std::fs::read_to_string(&path).ok().as_deref() != Some(super::COORDINATOR_FLOW_PAGE_HTML) {
        std::fs::write(&path, super::COORDINATOR_FLOW_PAGE_HTML).map_err(failed)?;
    }
    Ok(path.to_string_lossy().into_owned())
}

/// The coordinator Tell it to re-read sends [`TELL_REREAD_MESSAGE`] to, checked to be one.
pub fn tell_coordinator_reread(
    db: &Connection,
    params: &Map<String, Value>,
) -> Result<SessionKey, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return Err(DomainStateError::bad_request(
            "projectId and sessionId name the coordinator.",
        ));
    };
    if read_coordinator(db, &project_id, &session_id)?.is_none() {
        return Err(DomainStateError::not_found(
            "That session is not a coordinator any more.",
        ));
    }
    Ok((project_id, session_id))
}

/// The line a new coordinator starts its first reply with, once: `None` for a coordinator that
/// already got it (or existed before it, already has threads or assistant replies, or woke on an
/// internal message rather than a user message) (CDXC:Coordinators 2026-12-27 SAF-4).
pub fn take_first_reply_line(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Option<String>, DomainStateError> {
    let id = format!("{}:{}", key.0, key.1);
    if read_json(db, HELLO_KEY)?.is_some_and(|shown| shown.get(&id).is_some()) {
        return Ok(None);
    }
    let mark_shown = || -> Result<(), DomainStateError> {
        super::playbook::in_write_transaction(db, |db| {
            let mut shown = read_json(db, HELLO_KEY)?.unwrap_or_else(|| json!({}));
            if shown.get(&id).is_none() {
                shown[id.as_str()] = json!(now_iso());
                write_json(db, HELLO_KEY, &shown)?;
            }
            Ok(())
        })
    };
    // An existing coordinator that already started threads must never emit a first-reply greeting.
    if !super::records::list_threads_for(db, &key.0, &key.1)?.is_empty() {
        mark_shown()?;
        return Ok(None);
    }
    if let Some(session) = repository.get_session(&key.0, &key.1)? {
        if let Some(messages) = super::drift::transcript_tail(&session) {
            let has_assistant_reply = messages.iter().any(|message| {
                message.role == crate::session_chat::SessionChatRole::Assistant
                    && !super::drift::text_of(message).is_empty()
            });
            if has_assistant_reply {
                mark_shown()?;
                return Ok(None);
            }
            // Do not greet an internal wake / handover / background notification (leave HELLO_KEY
            // untouched in case the coordinator has not received its first real human turn yet).
            if super::drift::turn_prompt_is_internal_wake(&messages) {
                return Ok(None);
            }
        }
    }
    let agents = agents_here(repository)?;
    let first = super::playbook::in_write_transaction(db, |db| {
        let mut shown = read_json(db, HELLO_KEY)?.unwrap_or_else(|| json!({}));
        if shown.get(&id).is_some() {
            return Ok(false);
        }
        shown[id.as_str()] = json!(now_iso());
        write_json(db, HELLO_KEY, &shown)?;
        Ok(true)
    })?;
    if !first {
        return Ok(None);
    }
    let (setup, _) = shared_setup(db, &agents)?;
    let hello = if super::control::config(db, key)?.work.is_empty() {
        first_reply_line(&setup)
    } else {
        "I’ll use this coordinator’s Control panel for new work and keep follow-ups with their original worker.".to_string()
    };
    // A coordinator converted from v1 adds one line offering to bring back the old one's parts.
    Ok(Some(
        match super::v2_rollout::bring_back_line(db, repository, key) {
            Some(line) => format!("{hello}\n{line}"),
            None => hello,
        },
    ))
}

/// Moves every coordinator's old setup into the shared one, once. gxserver runs it at start,
/// before it answers any request (server/foreground.rs), so every reader of the setup (Settings,
/// `start-thread --work`, older clients, settings sync) sees it migrated.
///
/// CDXC:Coordinators 2026-12-04 WHY:
/// The setup interview saved each coordinator's answers twice: as the user's default and as that coordinator's "Setup:" memory notes. The shared setup is that default. So: when no default was saved, the newest coordinator's notes become it, a standard low-usage choice (switch, wait, ask) staying that choice; a coordinator whose picks match it loses its notes (it follows Settings now); one whose picks differ keeps the difference as one ordinary memory note, so no choice the user made for it is lost and it keeps working as before (the user removes that note to follow the shared setup). Picks are compared by agent, model and effort ids, never by their labels, which change with the agent's list. Accounts the interview said threads never use are kept in that note too, since only the user's "Only when I pick it" in Settings > Accounts enforces them. "Setup offered:" notes go. A free-text or "split" low-usage rule the page has no choice for moves word for word into the playbook overrides, which reach every coordinator the same way. Coordinators that already worked (old setup notes, threads, or a playbook read) never get the first reply line. It runs at gxserver start, before the startup gate opens, so no reader ever sees the old notes without the shared setup; the write transaction keeps a second gxserver starting at the same moment from running it twice.
pub fn migrate_shared_setup(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Result<(), DomainStateError> {
    if read_json(db, MIGRATED_KEY)?.is_some() {
        return Ok(());
    }
    // Read before taking the write lock: the lineup comes from the sidebar's agent list.
    let agents = agents_here(repository)?;
    super::playbook::in_write_transaction(db, |db| migrate_in_transaction(db, &agents))
}

fn migrate_in_transaction(db: &Connection, agents: &[Agent]) -> Result<(), DomainStateError> {
    if read_json(db, MIGRATED_KEY)?.is_some() {
        return Ok(());
    }
    let coordinators = list_coordinators(db)?;
    let with_notes: Vec<(SessionKey, Vec<String>, String)> = coordinators
        .iter()
        .filter_map(|coordinator| {
            let notes =
                setup_notes(&json!({ "coordinator": { "memory": coordinator.memory_value() } }));
            (!notes.is_empty()).then(|| (coordinator.key(), notes, coordinator.updated_at.clone()))
        })
        .collect();
    if setup_default(db)?.is_none() {
        if let Some((_, notes, _)) = with_notes.iter().max_by(|a, b| a.2.cmp(&b.2)) {
            let mut setup = setup_from_notes(notes, agents, &base_setup(agents));
            save(db, &mut setup)?;
        }
    }
    let (mut shared, _) = shared_setup_as_saved(db, agents)?;
    // A low-usage rule the page has no choice for becomes an override, word for word.
    let mut moved_rule = None;
    if matches!(shared.low.as_str(), "own" | "share") && !shared.rule.trim().is_empty() {
        let rule = format!("When usage runs low: {}", shared.rule.trim());
        let overrides = super::playbook_overrides(db)?;
        if !overrides.contains(&rule) {
            let text = if overrides.is_empty() {
                rule
            } else {
                format!("{overrides}\n\n{rule}")
            };
            super::write_synced_playbook_overrides(db, Some(&json!({ "text": text })))?;
        }
        moved_rule = Some(MovedRule {
            split: shared.low == "share",
            other: shared.other.as_ref().map(|agent| agent.id.clone()),
            rule: shared.rule.trim().to_string(),
        });
        shared.low = if shared.low == "share" {
            "switch"
        } else {
            "ask"
        }
        .to_string();
        save(db, &mut shared)?;
    }
    let mut hello = read_json(db, HELLO_KEY)?.unwrap_or_else(|| json!({}));
    for coordinator in coordinators {
        let key = coordinator.key();
        let met_old_setup = coordinator.memory.iter().any(|note| {
            let text = note.text.trim_start();
            text.starts_with(SETUP_NOTE_PREFIX) || text.starts_with(SETUP_OFFERED_PREFIX)
        });
        let worked = met_old_setup
            || !super::list_threads_for(db, &key.0, &key.1)?.is_empty()
            || super::playbook::has_read_guide(db, &key)?;
        if worked {
            hello[format!("{}:{}", key.0, key.1).as_str()] = json!("before");
        }
        let Some(mut record) = read_coordinator(db, &key.0, &key.1)? else {
            continue;
        };
        let own: Vec<String> = record
            .memory
            .iter()
            .filter_map(|note| note.text.trim_start().strip_prefix(SETUP_NOTE_PREFIX))
            .map(str::trim)
            .filter(|line| differs_from_shared(line, agents, &shared, moved_rule.as_ref()))
            .map(str::to_string)
            .collect();
        let before = record.memory.len();
        record.memory.retain(|note| {
            let text = note.text.trim_start();
            !text.starts_with(SETUP_NOTE_PREFIX) && !text.starts_with(SETUP_OFFERED_PREFIX)
        });
        if !own.is_empty() {
            let new_id = super::records::allocate_memory_note_id(db, &record.key(), &record.memory);
            record.memory.push(CoordinatorMemoryNote {
                id: new_id,
                text: format!(
                    "This coordinator's own setup, kept from before Settings > Coordinators (the user's earlier choice; it outranks the shared setup until the user says otherwise, so pass these start-thread flags and keep to these limits): {}",
                    own.join("; ")
                ),
                created_at: now_iso(),
                until: None,
                for_release: None,
            });
        }
        if record.memory.len() != before || !own.is_empty() {
            write_coordinator(db, &record)?;
        }
    }
    write_json(db, HELLO_KEY, &hello)?;
    write_json(db, MIGRATED_KEY, &json!(now_iso()))
}

/// Whether one line of a coordinator's old setup ("large, complex work: …", without the
/// "Setup:" prefix) says something the shared setup does not, so the coordinator keeps it.
/// The low-usage rule the migration moved into the playbook overrides.
struct MovedRule {
    /// Ghostex's "split" sentence (worded with today's model names), else the user's own words.
    split: bool,
    other: Option<String>,
    rule: String,
}

fn differs_from_shared(
    line: &str,
    agents: &[Agent],
    shared: &Setup,
    moved_rule: Option<&MovedRule>,
) -> bool {
    let Some((head, rest)) = line.split_once(": ") else {
        return false;
    };
    let note = setup_from_notes(&[format!("{SETUP_NOTE_PREFIX} {line}")], agents, shared);
    if let Some(index) = KINDS
        .iter()
        .position(|(_, title, _, _)| head.eq_ignore_ascii_case(title))
    {
        // An agent this computer does not list any more: keep the line rather than lose it.
        let named = rest
            .split_once("--agent ")
            .and_then(|(_, after)| after.split([' ', ')']).next());
        if named.is_some_and(|id| find_agent(agents, id).is_none()) {
            return true;
        }
        let (a, b) = (&note.work[index], &shared.work[index]);
        return (a.agent.as_str(), a.model.as_str(), a.effort.as_str())
            != (b.agent.as_str(), b.model.as_str(), b.effort.as_str());
    }
    match head {
        "when usage runs low" => match note.low.as_str() {
            // A rule the page has no choice for: kept unless it is the one that became an override
            // (a split by the agent it splits with, since its model names change).
            "share" => !moved_rule.is_some_and(|moved| {
                moved.split && moved.other == note.other.as_ref().map(|agent| agent.id.clone())
            }),
            "own" => {
                !moved_rule.is_some_and(|moved| !moved.split && moved.rule == low_usage_rule(rest))
            }
            choice => {
                let other = |setup: &Setup| setup.other.as_ref().map(|agent| agent.id.clone());
                choice != shared.low || (choice == "switch" && other(&note) != other(shared))
            }
        },
        // Only Settings > Accounts' Manual modes enforce these, so a list is kept.
        "accounts threads never use" => !note.never_use.is_empty(),
        "computers threads may run on" => {
            let sorted = |list: &Option<Vec<String>>| {
                list.clone().map(|mut list| {
                    list.sort();
                    list
                })
            };
            sorted(&note.computers) != sorted(&shared.computers)
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shape_has_the_rows_of_the_page() {
        let known = |own: &str| {
            let computer = |id: &str, name: &str| (id.to_string(), name.to_string());
            [computer("S-own", own), computer("S-attic", "Attic")]
        };
        let rule = |name: &str, rule: &str| json!({ "name": name, "rule": rule });
        for (stored, expected) in [
            // Nothing chosen yet: another computer waits until the user is away.
            (None, (2, true, true)),
            (
                Some(json!({
                    "lowUsage": { "choice": "ask" },
                    "computerRules": {
                        "S-attic": rule("Attic", "always"),
                        "S-harbour": rule("Harbour", "never"),
                    },
                })),
                (3, false, false),
            ),
            // An older Ghostex's list of names.
            (
                Some(json!({ "computers": ["Studio"], "lowUsage": { "choice": "switch" } })),
                (2, false, true),
            ),
        ] {
            let base = playbook_setup(&[], &None);
            let setup = match &stored {
                Some(stored) => setup_from_json(stored, &[], &base),
                None => base,
            };
            let page = computer_rows(&setup.rules, &known("Studio"));
            let shape = shape_of(stored.as_ref(), &computer_rows(&setup.rules, &known("")));
            let (computers, waits, switches) = expected;
            assert_eq!(shape["computers"], computers, "{stored:?}");
            assert_eq!(page.len(), computers);
            assert_eq!(shape["waitsForAway"], waits, "{stored:?}");
            assert_eq!(page.iter().any(|row| row["rule"] == "away"), waits);
            assert_eq!(shape["switchesAgent"], switches, "{stored:?}");
            assert_eq!(setup.low == "switch", switches);
        }
    }
}
