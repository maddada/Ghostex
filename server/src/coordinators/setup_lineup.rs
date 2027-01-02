//! The coordinator setup's lineup and picks: the agents threads can run on with their current
//! models and efforts, one pick of agent, model and effort per kind of work, and the shared setup
//! read back from what gxserver saved (or, for the migration, from a coordinator's old "Setup:"
//! memory notes). Moved here from the CLI's setup interview (ghostex_cli/coordinator/setup.rs) so
//! the Settings page, `start-thread` and `setup show` read one copy (settings.rs).
//!
//! CDXC:Coordinators 2026-11-26 DECISION:
//! The user, for the interview: each kind of work "a choice of agent + model + effort, only from agents and models signed in and working", "Offer only current models: keep the newest generation of each family", never Flash, Lite or Mini tiers or Cursor Composer. When usage runs low they picked "Switch when low" with the other agent's models "matched by kind", so the fallback takes the other agent's main model at High for large work, Medium for hard and Low for simple. Computers default to all.
//! SEE-ALSO: server/src/coordinators/settings.rs (the shared setup and its endpoints), server/src/ghostex_cli/coordinator/threads.rs (`start-thread --work`).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::kinds::Kind;
use super::{SETUP_NOTE_PREFIX, SETUP_VERSION};

/// When usage runs low, before the user picks: one of `LOW_USAGE_CHOICES` (settings.rs).
pub(crate) const LOW_USAGE_AT_FIRST: &str = "switch";

/// The three kinds of work: key, title, what it covers, and the effort the fallback agent matches
/// it with.
pub(crate) const KINDS: [(&str, &str, &str, &str); 3] = [
    (
        "large",
        "Large, complex work",
        "Features and refactors across many files.",
        "high",
    ),
    (
        "hard",
        "Hard, focused work",
        "A tricky bug or a careful change in a few files.",
        "medium",
    ),
    (
        "simple",
        "Simple, contained work",
        "A one-file fix, a copy change, a quick look.",
        "low",
    ),
];

/// The playbook's picks before the user answers: agent family, model value, effort.
pub(crate) const DEFAULT_WORK: [(&str, &str, &str); 3] = [
    ("claude", "opus[1m]", "high"),
    ("claude", "opus[1m]", "medium"),
    ("claude", "sonnet", "high"),
];

/// Model tiers the interview never offers (the user: never Flash, Lite or Mini tiers, or Cursor
/// Composer), plus the ones that are not a model to work on (auto, orchestrators, fast and
/// special-purpose variants).
pub(crate) const NEVER_OFFERED: [&str; 13] = [
    "flash",
    "lite",
    "mini",
    "nano",
    "haiku",
    "composer",
    "orchestrator",
    "healthcare",
    "fast",
    "ultrafast",
    "cyber",
    "oss",
    "auto",
];

pub(crate) const NO_MODEL: &str = "Its own model";

// ---------------------------------------------------------------------------------------------
// The lineup: agents, their current models and efforts.

#[derive(Clone, Debug)]
pub(crate) struct Model {
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) efforts: Vec<(String, String)>,
    pub(crate) default_effort: Option<String>,
    /// Listed under the picker's Legacy models.
    pub(crate) legacy: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Agent {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) family: String,
    pub(crate) icon: String,
    /// The current models, the ones the page offers.
    pub(crate) models: Vec<Model>,
    /// Every model, to read back a pick the page no longer offers.
    pub(crate) all_models: Vec<Model>,
    pub(crate) default_model: Option<String>,
    /// What Ghostex knows of its usage, for its tile.
    pub(crate) note: String,
}

impl Agent {
    pub(crate) fn short(&self) -> String {
        self.name
            .strip_suffix(" CLI")
            .unwrap_or(&self.name)
            .to_string()
    }

    /// Its main model among the offered ones: its own default, else (when the interview never
    /// offers that default, as Cursor's Composer) its newest Claude Opus, else its first row. Cursor
    /// had read "Grok 4.7", the first row of its picker, on every tile.
    pub(crate) fn main_model(&self) -> Option<&Model> {
        self.default_model
            .as_deref()
            .and_then(|value| self.models.iter().find(|model| model.value == value))
            .or_else(|| {
                self.models
                    .iter()
                    .filter_map(|model| {
                        let (family, version) = family_and_version(&model.value);
                        family.ends_with("|claude opus").then_some((version, model))
                    })
                    .max_by(|a, b| a.0.cmp(&b.0))
                    .map(|(_, model)| model)
            })
            .or_else(|| self.models.first())
    }

    pub(crate) fn model(&self, wanted: &str) -> Option<&Model> {
        let wanted = wanted.trim();
        self.models
            .iter()
            .chain(self.all_models.iter())
            .find(|model| model.value == wanted || model.label.eq_ignore_ascii_case(wanted))
    }
}

pub(crate) fn model_rows(value: &Value) -> Vec<Model> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let value = model["value"].as_str()?.to_string();
            Some(Model {
                label: model["label"].as_str().unwrap_or(&value).to_string(),
                // A thread may run at every level the model has (`threadEfforts`, setup_options.rs).
                efforts: model["threadEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|effort| {
                        let value = effort["value"].as_str()?.to_string();
                        let label = effort["label"].as_str().unwrap_or(&value).to_string();
                        Some((value, label))
                    })
                    .collect(),
                default_effort: model["defaultEffort"].as_str().map(str::to_string),
                legacy: model["legacy"].as_bool() == Some(true),
                value,
            })
        })
        .collect()
}

pub(crate) fn tokens(value: &str) -> Vec<String> {
    value
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

/// A model's family and version: the vendor (each Claude tier on its own, since Fable 5.2 sits
/// beside Opus 5.5, while GPT 6.2 Sol and Astra share one generation) and every number in its id.
pub(crate) fn family_and_version(value: &str) -> (String, Vec<u64>) {
    let (route, id) = value.split_once('/').unwrap_or(("", value));
    let id = id.split('[').next().unwrap_or(id);
    let id = id
        .strip_prefix("cursor-")
        .unwrap_or(id)
        .to_ascii_lowercase();
    let words: Vec<String> = id
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    let numbers: Vec<u64> = id
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|number| number.parse().ok())
        .collect();
    let vendor = words.first().cloned().unwrap_or_else(|| id.clone());
    let family = if vendor == "claude" {
        words
            .iter()
            .filter(|word| matches!(word.as_str(), "claude" | "opus" | "sonnet" | "fable"))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        vendor
    };
    (format!("{route}|{family}"), numbers)
}

/// The models worth offering: no never-offered tier, no catch-all OpenRouter route (hundreds of
/// models), nothing under Legacy models, and of each family only its newest generation. A model without a version (an alias
/// such as `opus[1m]`) always follows the newest, so it stays.
pub(crate) fn current_models(models: &[Model]) -> Vec<Model> {
    let offered: Vec<&Model> = models
        .iter()
        .filter(|model| {
            !model.value.is_empty() && !model.value.starts_with("openrouter/") && !model.legacy
        })
        .filter(|model| {
            !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(&model.value)
        })
        .filter(|model| {
            !tokens(&model.value)
                .iter()
                .any(|token| NEVER_OFFERED.contains(&token.as_str()))
        })
        .collect();
    let mut newest: std::collections::BTreeMap<String, Vec<u64>> = Default::default();
    for model in &offered {
        let (family, version) = family_and_version(&model.value);
        if version.is_empty() {
            continue;
        }
        let entry = newest.entry(family).or_default();
        if version > *entry {
            *entry = version;
        }
    }
    offered
        .into_iter()
        .filter(|model| {
            let (family, version) = family_and_version(&model.value);
            version.is_empty() || newest.get(&family) == Some(&version)
        })
        .cloned()
        .collect()
}

/// Agents whose catalog lineup already reflects the models the user enabled in that agent
/// (rather than a fixed built-in catalog that needs trimming).
///
/// CDXC:Coordinators 2026-12-06 DECISION:
/// GitHub #1268: user decided "Show every model enabled in OpenCode" in the coordinator setup
/// lineup and Settings > Coordinators, keeping `current_models`'s trimming only for agents
/// without a user-enabled list. OpenCode's `/api/model` already reports the models enabled in
/// the user's OpenCode config (including ids carrying a `NEVER_OFFERED` token such as
/// `opencode-go/deepseek-v4.1-flash`, older generations alongside newer ones such as
/// `zai-coding-plan/glm-5.3` beside `glm-5.4`, and enabled `openrouter/` models), so every
/// concrete model it reports stays offered.
pub(crate) fn has_user_enabled_models(family: &str) -> bool {
    family == "opencode"
}

/// The models offered for one agent: every concrete model it lists when the agent reports a
/// user-enabled list ([`has_user_enabled_models`]), else [`current_models`]'s trimmed lineup.
pub(crate) fn offered_models(family: &str, models: &[Model]) -> Vec<Model> {
    if has_user_enabled_models(family) {
        return models
            .iter()
            .filter(|model| {
                !model.value.is_empty()
                    && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(
                        &model.value,
                    )
            })
            .cloned()
            .collect();
    }
    current_models(models)
}

/// What Ghostex knows of an agent's usage, for its tile (nothing when it has no reading).
/// The agents a coordinator's threads can run on, with their offered models (from
/// [`super::coordinator_options_from_hud`]).
pub(crate) fn lineup(options: &Value) -> Vec<Agent> {
    options["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row["agentId"].as_str()?.to_string();
            let family = row["family"].as_str().unwrap_or_default().to_string();
            let all_models = model_rows(&row["models"]);
            let model_family = if family.is_empty() {
                id.as_str()
            } else {
                family.as_str()
            };
            Some(Agent {
                name: row["name"].as_str().unwrap_or(&id).to_string(),
                models: offered_models(model_family, &all_models),
                family,
                icon: row["icon"].as_str().unwrap_or_default().to_string(),
                all_models,
                default_model: row["defaultModel"].as_str().map(str::to_string),
                note: String::new(),
                id,
            })
        })
        .collect()
}

pub(crate) fn find_agent<'a>(agents: &'a [Agent], wanted: &str) -> Option<&'a Agent> {
    let wanted = wanted.trim();
    agents
        .iter()
        .find(|agent| agent.id == wanted)
        .or_else(|| {
            agents.iter().find(|agent| {
                agent.name.eq_ignore_ascii_case(wanted)
                    || agent.short().eq_ignore_ascii_case(wanted)
            })
        })
        .or_else(|| agents.iter().find(|agent| agent.family == wanted))
}

// ---------------------------------------------------------------------------------------------
// One pick of agent, model and effort, and the setup as saved.

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Pick {
    pub(crate) agent: String,
    pub(crate) agent_label: String,
    pub(crate) model: String,
    pub(crate) model_label: String,
    pub(crate) effort: String,
    pub(crate) effort_label: String,
}

impl Pick {
    pub(crate) fn of(agent: &Agent, model: Option<&Model>, effort: Option<&str>) -> Pick {
        let effort = model.and_then(|model| {
            let wanted = effort
                .map(str::to_string)
                .or_else(|| model.default_effort.clone())?;
            nearest_effort(model, &wanted)
        });
        Pick {
            agent: agent.id.clone(),
            agent_label: agent.name.clone(),
            model: model.map(|model| model.value.clone()).unwrap_or_default(),
            model_label: model.map(|model| model.label.clone()).unwrap_or_default(),
            effort: effort.as_ref().map(|e| e.0.clone()).unwrap_or_default(),
            effort_label: effort.map(|e| e.1).unwrap_or_default(),
        }
    }

    pub(crate) fn from_json(value: &Value) -> Option<Pick> {
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_string();
        let agent = text("agent");
        (!agent.is_empty()).then(|| Pick {
            agent_label: Some(text("agentLabel"))
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| agent.clone()),
            agent,
            model: text("model"),
            model_label: text("modelLabel"),
            effort: text("effort"),
            effort_label: text("effortLabel"),
        })
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({
            "agent": self.agent,
            "agentLabel": self.agent_label,
            "model": self.model,
            "modelLabel": self.model_label,
            "effort": self.effort,
            "effortLabel": self.effort_label,
        })
    }
}

/// Where an effort level sits, lowest first (Ultra and Ultracode share the top); `None` for a level
/// Ghostex does not know.
fn effort_rank(effort: &str) -> Option<i64> {
    let rank = match effort {
        "none" | "off" => 0,
        "minimal" => 1,
        "low" => 2,
        "medium" => 3,
        "high" => 4,
        "xhigh" => 5,
        "max" => 6,
        "ultra" | "ultracode" | "ultrathink" => 7,
        _ => return None,
    };
    Some(rank)
}

/// A model's levels lowest first, for its effort dropdown (OpenCode lists a model's variants in
/// its own order, issue #1165); a list with a level of unknown rank keeps its order.
pub(crate) fn lowest_first<'a>(levels: &[&'a str]) -> Vec<&'a str> {
    let mut sorted = levels.to_vec();
    if sorted.iter().all(|level| effort_rank(level).is_some()) {
        sorted.sort_by_key(|level| effort_rank(level));
    }
    sorted
}

/// `wanted` when the model has it, else the closest level it has (Low is closest to Medium, XHigh
/// to High, Max to XHigh), else none.
pub(crate) fn nearest_effort(model: &Model, wanted: &str) -> Option<(String, String)> {
    let wanted = wanted.trim().to_ascii_lowercase();
    if let Some(found) = model
        .efforts
        .iter()
        .find(|(value, label)| *value == wanted || label.eq_ignore_ascii_case(&wanted))
    {
        return Some(found.clone());
    }
    let at = effort_rank(&wanted)?;
    model
        .efforts
        .iter()
        .filter_map(|effort| {
            let rank = effort_rank(&effort.0)?;
            Some(((rank - at).abs(), -rank, effort))
        })
        .min_by_key(|(distance, rank, _)| (*distance, *rank))
        .map(|(_, _, effort)| effort.clone())
}

#[derive(Clone, Debug)]
pub(crate) struct Setup {
    /// The first model of each kind of work.
    pub(crate) work: [Pick; 3],
    /// The models each kind of work goes on with once the ones before have no room, in order.
    ///
    /// CDXC:Coordinators 2027-01-01 DECISION:
    /// User (GitHub discussion #3600, Q4056 to Q4060): a kind of work can name several models, below each other in its row, used in order: the first with room gets the thread, and it is the first again once that has room. "keep in mind we should prefer switching to another account within the same provider before switching to the next provider": a model has room while any account of its agent has. Kept beside `work`, so an older Ghostex or phone goes on with the first model.
    pub(crate) then: [Vec<Pick>; 3],
    /// Start with the model that would waste most at its reset (kinds.rs), by kind of work.
    pub(crate) most_left: [bool; 3],
    /// A fixed kind left out of this coordinator. Never part of the shared setup on disk.
    pub(crate) unused: [bool; 3],
    /// Where each fixed kind's threads start, as [`Kind::computer`].
    pub(crate) computer: [String; 3],
    /// The user's own kinds of work (kinds.rs).
    pub(crate) kinds: Vec<Kind>,
    /// A thread whose model runs out while it works goes on with the next one of its list by
    /// itself (accounts/next_model.rs); on unless the user turned it off.
    pub(crate) carry_on: bool,
    /// "stay", "switch", "share", "ask" or "own".
    pub(crate) low: String,
    pub(crate) other: Option<Agent>,
    pub(crate) other_work: Vec<Pick>,
    pub(crate) rule: String,
    pub(crate) never_use: Vec<String>,
    /// The names an older Ghostex lets threads run on, written from `rules` (`None` is all).
    pub(crate) computers: Option<Vec<String>>,
    /// When agents may start work on each computer (free_computers/rules.rs).
    pub(crate) rules: crate::free_computers::rules::ComputerRules,
}

/// How many models one kind of work can name.
pub(crate) const MODELS_MAX: usize = 6;

impl Setup {
    /// The models of a kind of work (its index in [`KINDS`]), in the order they are used.
    pub(crate) fn models(&self, index: usize) -> Vec<Pick> {
        std::iter::once(&self.work[index])
            .chain(&self.then[index])
            .cloned()
            .collect()
    }

    /// Saves `models` as a kind's list; an empty one changes nothing.
    pub(crate) fn set_models(&mut self, index: usize, models: Vec<Pick>) {
        let mut models = models.into_iter();
        if let Some(first) = models.next() {
            self.work[index] = first;
            self.then[index] = models.collect();
        }
    }

    /// Another choice for low usage, and another agent to switch to, where given.
    pub(crate) fn low_usage_instead(&mut self, choice: Option<&str>, other: Option<&Agent>) {
        if let Some(choice) = choice {
            self.low = choice.to_string();
        }
        if let Some(other) = other {
            self.other = Some(other.clone());
            self.other_work = matched_work(other);
        }
        if choice.is_some() || other.is_some() {
            self.rule = rule_for(
                &self.low,
                &self.main_label(),
                self.other.as_ref(),
                &self.other_work,
            );
        }
    }

    pub(crate) fn main_label(&self) -> String {
        short_name(&self.work[0].agent_label)
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut value = json!({
            "version": SETUP_VERSION,
            "work": {
                "large": self.work[0].to_json(),
                "hard": self.work[1].to_json(),
                "simple": self.work[2].to_json(),
            },
            "then": {
                "large": picks_json(&self.then[0]),
                "hard": picks_json(&self.then[1]),
                "simple": picks_json(&self.then[2]),
            },
            "carryOn": self.carry_on,
            "lowUsage": {
                "choice": self.low,
                "otherAgent": self.other.as_ref().map(|agent| agent.id.clone()),
                "otherAgentLabel": self.other.as_ref().map(|agent| agent.name.clone()),
                "otherWork": self.other_work.iter().map(Pick::to_json).collect::<Vec<_>>(),
                "rule": self.rule,
            },
            "neverUse": self.never_use,
            "computers": match &self.computers {
                None => json!("all"),
                Some(list) => json!(list),
            },
            "updatedAt": chrono::Utc::now().to_rfc3339(),
        });
        self.write_kinds(&mut value);
        self.rules.write(&mut value);
        value
    }
}

fn picks_json(picks: &[Pick]) -> Vec<Value> {
    picks.iter().map(Pick::to_json).collect()
}

pub(crate) fn short_name(name: &str) -> String {
    name.strip_suffix(" CLI").unwrap_or(name).to_string()
}

/// The fallback agent's models, matched by kind of work: its main model at the kind's effort.
pub(crate) fn matched_work(other: &Agent) -> Vec<Pick> {
    KINDS
        .iter()
        .map(|(_, _, _, effort)| Pick::of(other, other.main_model(), Some(effort)))
        .collect()
}

/// The sentence the coordinator follows when usage runs low.
pub(crate) fn rule_for(
    low: &str,
    main: &str,
    other: Option<&Agent>,
    other_work: &[Pick],
) -> String {
    let other_name = other
        .map(|agent| agent.short())
        .unwrap_or_else(|| "another agent".to_string());
    let lineup = other_work
        .iter()
        .zip(KINDS.iter())
        .map(|(pick, (key, _, _, _))| {
            let model = if pick.model_label.is_empty() {
                NO_MODEL.to_ascii_lowercase()
            } else {
                pick.model_label.clone()
            };
            let effort = if pick.effort_label.is_empty() {
                String::new()
            } else {
                format!(" {}", pick.effort_label)
            };
            format!("{key} work {model}{effort}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let lineup = if lineup.is_empty() {
        String::new()
    } else {
        format!(" ({lineup})")
    };
    match low {
        "stay" => format!("stay on {main}: once every {main} account is low, threads wait for the reset; never switch agent."),
        "switch" => format!("{main} until every {main} account is low, then every new thread on {other_name}{lineup}."),
        "share" => format!("split new threads between {main} and {other_name}; once every {main} account is low, every new thread on {other_name}{lineup}."),
        _ => format!("ask the user each time, before {main} runs out."),
    }
}

/// The coordinator's own agent and model (`/api/readSessionChat`'s `selectedOptions`), what its
/// threads run on before any setup.
pub(crate) type Own = Option<(String, String)>;

/// The setup before any answer: the coordinator's own agent and model at High, Medium and Low
/// effort for large, hard and simple work, else (its agent is not in the lineup) the playbook's
/// picks on this computer's lineup.
///
/// CDXC:Coordinators 2026-11-26 DECISION:
/// The user, of a new coordinator whose user skips the setup: "they can just ask for anything and the coordinator starts working with defaults: High / Medium / Low effort of the same agent and model the coordinator itself runs on, for large / focused / simple work".
pub(crate) fn playbook_setup(agents: &[Agent], own: &Own) -> Setup {
    let own_agent = own.as_ref().and_then(|(agent, model)| {
        let agent = find_agent(agents, agent)?;
        Some((agent, agent.model(model).or_else(|| agent.main_model())))
    });
    let work = match own_agent {
        Some((agent, own_model)) => {
            KINDS.map(|(_, _, _, effort)| Pick::of(agent, own_model, Some(effort)))
        }
        None => DEFAULT_WORK.map(|(family, model, effort)| {
            let agent = find_agent(agents, family).or_else(|| agents.first());
            match agent {
                Some(agent) => {
                    let model = agent
                        .models
                        .iter()
                        .find(|m| m.value == model)
                        .or_else(|| agent.main_model());
                    Pick::of(agent, model, Some(effort))
                }
                None => Pick {
                    agent: family.to_string(),
                    agent_label: "Claude".to_string(),
                    model: model.to_string(),
                    model_label: String::new(),
                    effort: effort.to_string(),
                    effort_label: String::new(),
                },
            }
        }),
    };
    let main = work[0].agent.clone();
    let other = agents
        .iter()
        .filter(|agent| agent.id != main && !agent.note.is_empty())
        .find(|agent| !agent.note.contains("no room"))
        .or_else(|| agents.iter().find(|agent| agent.id != main))
        .cloned();
    let other_work = other.as_ref().map(matched_work).unwrap_or_default();
    let mut setup = Setup {
        work,
        then: Default::default(),
        most_left: Default::default(),
        unused: Default::default(),
        computer: Default::default(),
        kinds: Vec::new(),
        carry_on: true,
        low: LOW_USAGE_AT_FIRST.to_string(),
        other,
        other_work,
        rule: String::new(),
        never_use: Vec::new(),
        computers: None,
        rules: Default::default(),
    };
    setup.rule = rule_for(
        &setup.low,
        &setup.main_label(),
        setup.other.as_ref(),
        &setup.other_work,
    );
    setup
}

/// A saved setup (the user's default, or a normalized one handed to `save`), read onto this
/// computer's lineup; what it names that is gone here falls back to `base`.
/// A saved thread pick on the newest version of its family that `agent` offers
/// (agent_model_follow.rs); the pick as saved when nothing newer is listed.
fn follow_newest(agent: &Agent, pick: Pick) -> Pick {
    if pick.model.is_empty() {
        return pick;
    }
    let effort = Some(pick.effort.as_str()).filter(|effort| !effort.is_empty());
    let Some(newer) = crate::agent_model_follow::follow(&agent.family, &pick.model, effort, None)
    else {
        return pick;
    };
    match agent.model(&newer.model) {
        Some(model) => Pick::of(agent, Some(model), newer.effort.as_deref()),
        None => pick,
    }
}

pub(crate) fn setup_from_json(value: &Value, agents: &[Agent], base: &Setup) -> Setup {
    setup_from_json_with(value, agents, base, true)
}

/// [`setup_from_json`] with each thread pick as the user saved it, for the paths that write the
/// setup back: a newer version a pick follows is used, never saved over the pick.
pub(crate) fn setup_from_json_as_saved(value: &Value, agents: &[Agent], base: &Setup) -> Setup {
    setup_from_json_with(value, agents, base, false)
}

/// A saved pick on this computer's lineup; one whose agent, model or effort isn't offered here
/// stays as it was saved.
pub(super) fn on_lineup(agents: &[Agent], pick: Pick, follow: bool) -> Pick {
    let Some(agent) = find_agent(agents, &pick.agent) else {
        return pick;
    };
    let pick = if follow {
        follow_newest(agent, pick)
    } else {
        pick
    };
    // Keep an explicit unavailable pick visible. A launch must not silently
    // trade a saved model or effort for a nearby one after a catalog refresh.
    let model = if pick.model.is_empty() {
        agent.main_model()
    } else {
        agent.model(&pick.model)
    };
    let effective = Pick::of(
        agent,
        model,
        Some(&pick.effort)
            .filter(|e| !e.is_empty())
            .map(String::as_str),
    );
    if (!pick.model.is_empty() && model.is_none())
        || (!pick.effort.is_empty() && !effective.effort.eq_ignore_ascii_case(&pick.effort))
    {
        pick
    } else {
        effective
    }
}

fn setup_from_json_with(value: &Value, agents: &[Agent], base: &Setup, follow: bool) -> Setup {
    let mut setup = base.clone();
    for (index, (key, _, _, _)) in KINDS.iter().enumerate() {
        if let Some(pick) = Pick::from_json(&value["work"][key]) {
            setup.work[index] = on_lineup(agents, pick, follow);
        }
        if let Some(then) = value["then"][key].as_array() {
            setup.then[index] = then
                .iter()
                .filter_map(Pick::from_json)
                .take(MODELS_MAX - 1)
                .map(|pick| on_lineup(agents, pick, follow))
                .collect();
        }
    }
    setup.read_kinds(value, agents, follow);
    setup.carry_on = value["carryOn"].as_bool().unwrap_or(base.carry_on);
    let low = &value["lowUsage"];
    if let Some(choice) = low["choice"].as_str() {
        setup.low = choice.to_string();
    }
    if let Some(other) = low["otherAgent"]
        .as_str()
        .and_then(|other| find_agent(agents, other))
    {
        setup.other = Some(other.clone());
        setup.other_work = matched_work(other);
    }
    setup.rule = match low["rule"].as_str() {
        Some(rule) if setup.low == "own" && !rule.trim().is_empty() => rule.trim().to_string(),
        _ => rule_for(
            &setup.low,
            &setup.main_label(),
            setup.other.as_ref(),
            &setup.other_work,
        ),
    };
    if let Some(never) = value["neverUse"].as_array() {
        setup.never_use = never
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    }
    setup.computers = match &value["computers"] {
        Value::Array(list) => Some(
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        ),
        _ => None,
    };
    setup.rules =
        crate::free_computers::rules::ComputerRules::from_setup(value, setup.computers.as_ref());
    setup
}

/// A coordinator's "Setup:" notes.
pub(crate) fn setup_notes(view: &Value) -> Vec<String> {
    view["coordinator"]["memory"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|note| note["text"].as_str().or_else(|| note.as_str()))
        .filter(|text| text.trim_start().starts_with(SETUP_NOTE_PREFIX))
        .map(str::to_string)
        .collect()
}

/// The rule of a "when usage runs low" note, without the `(start-thread …)` flags a switch or
/// split note ends with.
pub(crate) fn low_usage_rule(rest: &str) -> String {
    rest.split(" (start-thread ")
        .next()
        .unwrap_or(rest)
        .trim()
        .to_string()
}

/// Which of [`rule_for`]'s sentences a saved rule is, by its wording around the agent and model
/// names (those change with the agent's list): "stay", "switch", "share" or "ask"; "own" for a
/// rule in the user's own words.
pub(crate) fn low_choice_of(rule: &str) -> &'static str {
    if rule.starts_with("stay on ")
        && rule.contains(" account is low, threads wait for the reset; never switch agent")
    {
        "stay"
    } else if rule.starts_with("split new threads between ")
        && rule.contains(" account is low, every new thread on ")
    {
        "share"
    } else if rule.starts_with("ask the user each time, before ") && rule.ends_with(" runs out.") {
        "ask"
    } else if rule.contains(" until every ")
        && rule.contains(" account is low, then every new thread on ")
    {
        "switch"
    } else {
        "own"
    }
}

/// A coordinator's own notes read back into a setup: each kind of work from the `start-thread`
/// flags its line names, the rule word for word, the accounts and computers as listed.
pub(crate) fn setup_from_notes(notes: &[String], agents: &[Agent], base: &Setup) -> Setup {
    let mut setup = base.clone();
    let flag = |text: &str, name: &str| -> Option<String> {
        let at = text.find(&format!("--{name} "))? + name.len() + 3;
        Some(
            text[at..]
                .split(|c: char| c.is_whitespace() || c == ')' || c == ',')
                .next()?
                .to_string(),
        )
    };
    for note in notes {
        let body = note.trim_start()[SETUP_NOTE_PREFIX.len()..].trim();
        let Some((head, rest)) = body.split_once(": ") else {
            continue;
        };
        if let Some(index) = KINDS
            .iter()
            .position(|(_, title, _, _)| head.eq_ignore_ascii_case(title))
        {
            if let Some(agent) = flag(rest, "agent").and_then(|id| find_agent(agents, &id)) {
                let model = flag(rest, "model")
                    .and_then(|model| agent.model(&model).cloned())
                    .or_else(|| agent.main_model().cloned());
                setup.work[index] =
                    Pick::of(agent, model.as_ref(), flag(rest, "effort").as_deref());
            }
        } else if head == "when usage runs low" {
            setup.rule = low_usage_rule(rest);
            setup.low = low_choice_of(&setup.rule).to_string();
            if let Some(agent) = flag(rest, "agent").and_then(|id| find_agent(agents, &id)) {
                setup.other = Some(agent.clone());
                setup.other_work = matched_work(agent);
            }
            if setup.low != "own" {
                setup.rule = rule_for(
                    &setup.low,
                    &setup.main_label(),
                    setup.other.as_ref(),
                    &setup.other_work,
                );
            }
        } else if head == "accounts threads never use" {
            let list = rest.split(" (").next().unwrap_or(rest).trim();
            setup.never_use = if list == "none" {
                Vec::new()
            } else {
                list.split(", ").map(str::to_string).collect()
            };
        } else if head == "computers threads may run on" {
            setup.computers =
                (rest.trim() != "all").then(|| rest.split(", ").map(str::to_string).collect());
            setup.rules = crate::free_computers::rules::ComputerRules::from_setup(
                &Value::Null,
                setup.computers.as_ref(),
            );
        }
    }
    setup
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn model(value: &str, label: &str) -> Model {
        Model {
            value: value.into(),
            label: label.into(),
            efforts: vec![
                ("low".into(), "Low".into()),
                ("medium".into(), "Medium".into()),
                ("high".into(), "High".into()),
            ],
            default_effort: Some("high".into()),
            legacy: false,
        }
    }

    #[test]
    pub(crate) fn only_current_models_are_offered() {
        let models = [
            ("claude-fable-5-2", "Fable 5.2"),
            ("opus[1m]", "Opus 5.5"),
            ("haiku", "Haiku 5.5"),
            ("gpt-6.2-sol", "GPT 6.2 Sol"),
            ("gpt-6.2-astra", "GPT 6.2 Astra"),
            ("gpt-6.1-terra", "GPT 6.1 Terra"),
            ("gemini-4-neon", "Gemini 4 Neon"),
            ("gemini-3.8-flash", "Gemini 3.8 Flash"),
            ("claude-opus-5-5", "Opus 5.5"),
            ("claude-4.6-opus", "Opus 4.6"),
            ("composer-2.5", "Composer 2.5"),
            ("gpt-5.4-mini", "GPT-5.4 Mini"),
            ("openrouter/x/y-9", "Y 9"),
            ("auto", "Auto"),
        ]
        .map(|(value, label)| model(value, label));
        let kept: Vec<String> = current_models(&models)
            .into_iter()
            .map(|model| model.label)
            .collect();
        assert_eq!(
            kept,
            [
                "Fable 5.2",
                "Opus 5.5",
                "GPT 6.2 Sol",
                "GPT 6.2 Astra",
                "Gemini 4 Neon",
                "Opus 5.5"
            ]
        );
    }

    pub(crate) fn agent(id: &str, name: &str, models: Vec<Model>, default: &str) -> Agent {
        Agent {
            id: id.into(),
            name: name.into(),
            family: id.into(),
            icon: id.into(),
            all_models: models.clone(),
            models,
            default_model: Some(default.into()),
            note: String::new(),
        }
    }

    #[test]
    pub(crate) fn an_agent_whose_default_is_never_offered_starts_on_opus() {
        let all = [
            ("auto", "Auto"),
            ("grok-4.7", "Grok 4.7"),
            ("composer-2.5", "Composer 2.5"),
            ("claude-opus-5", "Opus 5"),
            ("claude-opus-5-5", "Opus 5.5"),
        ]
        .map(|(value, label)| model(value, label))
        .to_vec();
        let mut cursor = agent("cursor", "Cursor CLI", current_models(&all), "composer-2.5");
        cursor.all_models = all;
        assert_eq!(cursor.main_model().unwrap().label, "Opus 5.5");
    }

    #[test]
    pub(crate) fn efforts_fall_to_the_nearest_level() {
        let mut m = model("gemini-4-neon", "Gemini 4 Neon");
        assert_eq!(nearest_effort(&m, "low").unwrap().1, "Low");
        assert_eq!(nearest_effort(&m, "xhigh").unwrap().1, "High");
        m.efforts.clear();
        assert!(nearest_effort(&m, "high").is_none());
    }
}
