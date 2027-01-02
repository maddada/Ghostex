//! Which models a coordinator's thread may go on with once its own has no room: the list its kind
//! of work has in Settings > Coordinators or its Control panel case names, or the exact model it
//! was started with. `start-thread` writes it on the thread (`threadModels` in its runtime
//! settings); accounts/next_model.rs reads it when the thread is at its limit.
//!
//! `{ kind?, models?, carryOn?, exact?, now, left, mostLeft?, notBy? }`: `kind` (kinds.rs) follows
//! the list its coordinator has by then, `models` is the list it was started with (for one on
//! another computer, or whose kind is gone), `mostLeft` goes on with what would be wasted most,
//! `notBy` names the providers that did the work it checks, `exact` (`model` or `agent`) what was named for this thread instead of
//! a list, `now` the model the thread is on and `left` when it left which model.
//!
//! See CDXC:Coordinators 2027-01-01 DECISION in setup_lineup.rs and in accounts/next_model.rs.

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::kinds;
use super::setup_lineup::{find_agent, short_name, Pick};
use super::work_makers::NOT_BY;
use crate::domain::{DomainRepository, DomainStateError};

pub const THREAD_MODELS_KEY: &str = "threadModels";

/// How long a model the thread left, or that did not start, is passed over: what Ghostex last read
/// of its usage can be from before the limit.
const LEFT_FOR: chrono::Duration = chrono::Duration::hours(1);

/// A model of a thread's list, on this computer's agents.
#[derive(Clone, Debug)]
pub(crate) struct ListModel {
    pub agent: String,
    /// The agent's family (`claude` for a custom Claude agent).
    pub family: String,
    pub model: String,
    pub model_label: String,
    pub effort: String,
    /// "Sonnet 5.6 · Medium", or the agent's name when it runs its own model.
    pub label: String,
}

impl ListModel {
    fn name(&self) -> Value {
        json!({ "agent": self.agent, "model": self.model })
    }

    fn key(&self) -> String {
        format!("{}|{}", self.agent, self.model)
    }
}

pub(crate) struct ThreadModels {
    /// What the user asked for by name: "Opus 5.5", or an agent.
    pub exact: Option<String>,
    /// `exact` is a model, not only an agent.
    pub exact_model: bool,
    /// Go on with the next model without asking.
    pub carry_on: bool,
    pub models: Vec<ListModel>,
    /// Go on with what would waste most at its reset, not with the next in the list.
    pub most_left: bool,
    /// Not with a model of these makers (kinds.rs `maker`).
    not_by: Vec<String>,
    now_agent: String,
    now_model: String,
    left: Vec<(String, DateTime<Utc>)>,
}

impl ThreadModels {
    /// The thread still runs on what Ghostex gave it: a user who picked another agent in its chat
    /// decided for it.
    pub(crate) fn is_as_started(&self, agent_id: &str) -> bool {
        self.now_agent.is_empty() || self.now_agent.eq_ignore_ascii_case(agent_id)
    }

    /// The models to try next, in the list's order: not the one the thread is on, nor one it left
    /// a short while ago.
    pub(crate) fn others(&self, agent_id: &str, model: &str, now: DateTime<Utc>) -> Vec<ListModel> {
        let same = |one: &str, two: &str| !one.is_empty() && one.eq_ignore_ascii_case(two);
        self.models
            .iter()
            .filter(|next| {
                let current = next.agent.eq_ignore_ascii_case(agent_id)
                    && (next.model.is_empty()
                        || same(&next.model, &self.now_model)
                        || same(&next.model, model));
                !current
                    && !self
                        .not_by
                        .contains(&kinds::maker(&next.family, &next.model))
                    && !self
                        .left
                        .iter()
                        .any(|(key, at)| *key == next.key() && now - *at < LEFT_FOR)
            })
            .cloned()
            .collect()
    }
}

fn record_of(session: &Value) -> Option<&Map<String, Value>> {
    session
        .pointer(&format!("/runtimeSettings/{THREAD_MODELS_KEY}"))
        .and_then(Value::as_object)
}

/// What the thread `session`, which runs on `running` (empty when not known), may go on with;
/// `None` for every other chat.
pub(crate) fn thread_models(
    repository: &DomainRepository<'_>,
    session: &Value,
    running: &str,
) -> Result<Option<ThreadModels>, DomainStateError> {
    let Some(record) = record_of(session) else {
        return Ok(None);
    };
    let agents = super::settings::agents_here(repository)?;
    let db = repository.connection();
    let owner = session["projectId"]
        .as_str()
        .zip(session["sessionId"].as_str())
        .and_then(|(project, id)| super::records::read_thread(db, project, id).ok()?)
        .map(|thread| thread.coordinator_key());
    let (setup, _) = super::settings::setup_for(db, &agents, owner.as_ref())?;
    let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_string();
    let kind = record
        .get("kind")
        .and_then(Value::as_str)
        .and_then(|kind| setup.kind(kind));
    let most_left = match &kind {
        Some(kind) => kind.most_left,
        None => record.get("mostLeft") == Some(&json!(true)),
    };
    let picks: Vec<Pick> = match kind {
        Some(kind) => kind.models,
        None => record
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Pick::from_json)
            .collect(),
    };
    let models = picks
        .into_iter()
        .filter_map(|pick| {
            // An agent that isn't here any more has nothing to go on with.
            let agent = find_agent(&agents, &pick.agent)?;
            let label = match (pick.model_label.as_str(), pick.effort_label.as_str()) {
                ("", _) => short_name(&agent.name),
                (model, "") => model.to_string(),
                (model, effort) => format!("{model} \u{b7} {effort}"),
            };
            Some(ListModel {
                agent: agent.id.clone(),
                family: agent.family.clone(),
                model: pick.model,
                model_label: pick.model_label,
                effort: pick.effort,
                label,
            })
        })
        .collect();
    let left = record
        .get("left")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, at)| {
            let at = DateTime::parse_from_rfc3339(at.as_str()?).ok()?;
            Some((key.clone(), at.with_timezone(&Utc)))
        })
        .collect();
    let now = record.get("now").cloned().unwrap_or(Value::Null);
    let exact = record.get("exact").map(text).unwrap_or_default();
    let exact_model = exact == "model";
    // A model the user picked in the chat since is no longer the one that was asked for.
    let repicked = exact_model && {
        let agent = find_agent(&agents, now["agent"].as_str().unwrap_or_default());
        let known = |model: &str| agent?.model(model).map(|model| model.value.clone());
        now["model"]
            .as_str()
            .and_then(known)
            .zip(known(running))
            .is_some_and(|(asked, runs)| asked != runs)
    };
    let named = {
        let agent = find_agent(&agents, now["agent"].as_str().unwrap_or_default());
        let model = agent.and_then(|agent| agent.model(now["model"].as_str()?));
        match (model.filter(|_| exact_model), agent) {
            (Some(model), _) => model.label.clone(),
            (None, Some(agent)) if !exact_model => short_name(&agent.name),
            _ => text(&now[exact.as_str()]),
        }
    };
    Ok(Some(ThreadModels {
        exact: (!exact.is_empty() && !named.is_empty() && !repicked).then_some(named),
        exact_model,
        carry_on: record
            .get("carryOn")
            .and_then(Value::as_bool)
            .unwrap_or(setup.carry_on),
        models,
        most_left,
        not_by: record
            .get(NOT_BY)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        now_agent: text(&now["agent"]),
        now_model: text(&now["model"]),
        left,
    }))
}

/// The record of `session` once its thread went on with `next`, or (`started` false) once `next`
/// did not start.
pub(crate) fn after_move(session: &Value, next: &ListModel, started: bool) -> Option<Value> {
    let mut record = record_of(session)?.clone();
    let mut left = record
        .get("left")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let at = json!(Utc::now().to_rfc3339());
    if started {
        let now = record.get("now").cloned().unwrap_or(Value::Null);
        let part = |key: &str| now[key].as_str().unwrap_or_default().to_string();
        left.insert(format!("{}|{}", part("agent"), part("model")), at);
        record.insert("now".into(), next.name());
    } else {
        left.insert(next.key(), at);
    }
    record.insert("left".into(), Value::Object(left));
    Some(Value::Object(record))
}
