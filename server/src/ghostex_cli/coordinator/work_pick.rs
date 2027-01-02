//! `start-thread --work large|focused|simple|"<own kind>"`: the agent, model and effort the user set
//! for that kind of work in Settings > Coordinators or this coordinator's Control panel, with their When usage runs low choice applied, and
//! the computers threads may run on.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User (Q402, Q403): one shared setup in Settings > Coordinators decides the thread models by kind of work and what happens when usage runs low, and Ghostex applies it instead of the coordinator following memory notes. So `start-thread` picks them itself: Switch agent starts new threads on the agent the user named once every usable account of the usual one is low or out, Wait for reset stays on it, and Ask me keeps it and tells the coordinator to ask. Flags the coordinator passes (`--agent`, `--model`, `--effort`) still win: the user named another for this work, or a memory note says this coordinator differs.
//! CDXC:Coordinators 2026-12-31 DECISION:
//! The token usage review kept Opus 5.6 at high effort as the user's default and allowed the coordinator to choose a lighter model or effort for routine work. Those choices apply to the launch, without saving a different default.
//! A kind of work that names several models starts on the first with room (CDXC:Coordinators 2027-01-01 in server/src/coordinators/setup_lineup.rs), or on the one that would waste most at its reset (usage_room.rs); the choice for low usage counts once none has.
//! CDXC:Coordinators 2027-01-02 DECISION:
//! User (Q4253, GitHub #3686), of a review by another provider than the one that did the work: no other provider has room or is in the list, then the first model of the list does it and the coordinator says so in one line; what counts is who makes the model, so Opus inside Antigravity is Claude; two providers did the work, then a third one, else as in the first case.
//! SEE-ALSO: server/src/coordinators/settings.rs (the shared setup), server/src/coordinators/playbook_chapters.md (chapter `usage`).

use serde_json::{json, Value};

use super::command::flag_text;
use super::{setup, usage_room};
use crate::coordinators::agent_room::{
    provider_of, thread_model_room, ThreadModelRoom, THREAD_ROOM_ENDPOINT,
};
use crate::ghostex_cli::{
    agents,
    args::{Flags, ParsedArgs},
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

/// What `--work` resolved to.
pub(super) struct WorkPick {
    pub agent: String,
    pub model: String,
    pub effort: String,
    /// One line for the receipt: what was picked and why.
    pub note: String,
    /// The list it is from, for the thread to go on with (coordinators/thread_models.rs).
    pub models: Value,
}

/// Keep the list and its labels here. A connected computer gets only model identifiers
/// and returns one availability decision per position, including the low-usage alternatives.
struct Room(Vec<(Value, ThreadModelRoom)>);

impl Room {
    fn read(view: &Value, target: &Flags, models: &[Value], low: &Value) -> CliResult<Self> {
        let picks: Vec<_> = models.iter().chain(low["otherWork"].as_array().into_iter().flatten().take(3))
            .map(|pick| json!({"agent":agents::text(pick, "agent"),"model":agents::text(pick,"model")}))
            .collect();
        let rows = if flag_text(target, "computer").is_some() {
            let result = call_gxserver_rpc(THREAD_ROOM_ENDPOINT, &json!({"models":picks}), target)
                .map_err(|error| {
                    CliError::Other(format!(
                        "Usage readings are unavailable on the selected computer. {error}"
                    ))
                })?;
            serde_json::from_value::<Vec<ThreadModelRoom>>(result["models"].clone())
                .ok()
                .filter(|rows| rows.len() == picks.len())
                .ok_or_else(|| {
                    CliError::Other(
                        "The selected computer did not return readings for the requested models."
                            .into(),
                    )
                })?
        } else {
            let local = usage_room::read(view, target);
            let agents = local["agents"].as_array().ok_or_else(|| {
                CliError::Other("Usage readings are unavailable on this computer.".into())
            })?;
            thread_model_room(&picks, agents)
        };
        Ok(Self(picks.into_iter().zip(rows).collect()))
    }

    fn get(&self, pick: &Value) -> Option<&ThreadModelRoom> {
        self.0
            .iter()
            .find(|(query, _)| {
                query["agent"] == agents::text(pick, "agent")
                    && query["model"] == agents::text(pick, "model")
            })
            .map(|(_, row)| row)
    }

    fn order(&self, models: &[Value]) -> Vec<Value> {
        let mut ordered = models.to_vec();
        ordered.sort_by_key(|pick| {
            self.get(pick)
                .and_then(|row| row.rank)
                .unwrap_or(usize::MAX)
        });
        ordered
    }
}

fn room_flag(room: &Room, pick: &Value, own: bool) -> Option<String> {
    let row = room.get(pick)?;
    if own {
        row.flag.clone()
    } else {
        row.single.clone()
    }
}

fn state_words(flag: &str) -> &'static str {
    if flag == "out" {
        "out of room"
    } else {
        "low"
    }
}

/// The first of `models` with room, and one line on why. With none, the user's When an agent runs
/// low choice decides, as it does for a single model. `source` names where the list is from.
fn first_with_room(
    models: &[Value],
    words: &str,
    source: &str,
    low: &Value,
    fixed: Option<usize>,
    room: &Room,
) -> Option<(Value, String)> {
    let several = models.len() > 1;
    let flags: Vec<Option<String>> = models
        .iter()
        .map(|pick| room_flag(room, pick, several))
        .collect();
    let first = models.first()?;
    if let Some(at) = flags.iter().position(Option::is_none) {
        let pick = &models[at];
        let note = if at == 0 {
            format!("{words}: {} ({source})", setup::pick_words(pick))
        } else {
            let before: Vec<String> = models[..at]
                .iter()
                .zip(&flags)
                .map(|(pick, flag)| {
                    format!(
                        "{} is {}",
                        setup::pick_words(pick),
                        state_words(flag.as_deref().unwrap_or_default())
                    )
                })
                .collect();
            format!(
                "{words}: {} because {} ({source}: the next model in the list). Tell the user in one line.",
                setup::pick_words(pick),
                before.join(" and ")
            )
        };
        return Some((pick.clone(), note));
    }
    // Every one is low: the first that can still start.
    let at = flags
        .iter()
        .position(|flag| flag.as_deref() != Some("out"))
        .unwrap_or(0);
    let pick = &models[at];
    let state = if several {
        "every model of the list is low or out of room".to_string()
    } else {
        format!(
            "every {} account is {}",
            agents::text(first, "agentLabel"),
            state_words(flags[0].as_deref().unwrap_or_default())
        )
    };
    let mut note = format!("{words}: {} ({source})", setup::pick_words(pick));
    // The other agent's models are matched by kind: its main model at High for large work, Medium
    // for focused and Low for simple. An own kind goes by the effort it asks for itself.
    let other = match agents::text(first, "effort") {
        "none" | "minimal" | "low" => &low["otherWork"][2],
        "medium" => &low["otherWork"][1],
        _ => &low["otherWork"][0],
    };
    let other = fixed.map_or(other, |index| &low["otherWork"][index]);
    match agents::text(low, "choice") {
        "switch"
            if !agents::text(other, "agent").is_empty()
                && room_flag(room, other, false).as_deref() != Some("out") =>
        {
            let note = format!(
                "{words}: {} because {state} (Settings > Coordinators: switch agent). Tell the user in one line.",
                setup::pick_words(other)
            );
            return Some((other.clone(), note));
        }
        "stay" => note.push_str(&format!(
            "; {state}, so it waits for the reset (the user's choice). Tell the user in one line."
        )),
        _ => note.push_str(&format!(
            "; {state}: ask the user once whether to use another agent for new work (chapter usage)."
        )),
    }
    Some((pick.clone(), note))
}

/// Who did the work a kind with "Another provider than the work" skips.
#[derive(Default)]
struct Work {
    makers: Vec<String>,
}

/// The makers the launch found (server/src/coordinators/work_makers.rs), with those of threads on
/// other computers, which only this command can ask.
fn work_done_by(launch: &Value, flags: &Flags) -> Work {
    let mut makers: Vec<String> = launch["madeBy"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    for thread in launch["madeElsewhere"].as_array().into_iter().flatten() {
        let reference = thread.as_str().unwrap_or_default();
        let Ok((session, _)) = super::command::resolve_thread_session(reference, flags) else {
            continue;
        };
        if crate::coordinators::work_makers::checked_only(&session) {
            continue;
        }
        let settings = &session["runtimeSettings"];
        let agent = agents::text(&session, "agentId");
        let model = agents::text(settings, "agentModel");
        let maker = maker_of(agent, model);
        if !maker.is_empty() && !makers.contains(&maker) {
            makers.push(maker);
        }
    }
    Work { makers }
}

fn maker_of(agent: &str, model: &str) -> String {
    let family = provider_of(agent).unwrap_or(agent);
    crate::coordinators::kinds::maker(family, model)
}

/// The pick for `start-thread`: `None` when the coordinator named the agent itself without a kind
/// of work, or when no shared pick is configured. `launch` is what the coordinator's gxserver
/// answered (`resolve` in server/src/coordinators/control.rs).
pub(super) fn resolve(
    parsed: &ParsedArgs,
    view: &Value,
    flags: &Flags,
    target_flags: &Flags,
    launch: &Value,
) -> CliResult<Option<WorkPick>> {
    let named_agent = flag_text(&parsed.flags, "agent");
    let named_model = flag_text(&parsed.flags, "model");
    let kind_id = match agents::text(launch, "kind") {
        // An agent named without a kind of work: the coordinator's own choice, as before.
        "" if named_agent.is_some() => return Ok(None),
        "" => "hard",
        kind => kind,
    };
    let settings = setup::read_settings_for(flags, &view["coordinator"])?;
    let setup = &settings["setup"];
    let find = |id: &str| {
        let mut kinds = setup["allKinds"].as_array().into_iter().flatten();
        kinds.find(|kind| kind["id"] == id)
    };
    let Some(kind) = find(kind_id) else {
        return Err(CliError::Other(
            "That kind of work is no longer there. Read ghostex coordinator panel show again."
                .into(),
        ));
    };
    let from = find(agents::text(launch, "modelsFrom")).unwrap_or(kind);
    let models: Vec<Value> = from["models"].as_array().cloned().unwrap_or_default();
    let words = match kind_id {
        "large" => "large work".to_string(),
        "hard" => "focused work".to_string(),
        "simple" => "simple work".to_string(),
        _ => format!("\"{}\"", agents::text(kind, "name")),
    };
    let source = if kind["only"] == true {
        "Control panel"
    } else {
        "Settings > Coordinators"
    };
    if named_agent.is_some() || named_model.is_some() {
        // What the kind of work says of the agent or model that was named.
        let same = |pick: &&Value| {
            named_agent
                .as_deref()
                .is_none_or(|agent| pick["agent"] == agent)
                && named_model
                    .as_deref()
                    .is_none_or(|model| pick["model"] == model)
        };
        let selected = models.iter().find(same).or_else(|| {
            if named_agent.is_none() {
                models.first()
            } else {
                None
            }
        });
        return Ok(selected.map(|pick| WorkPick {
            agent: agents::text(pick, "agent").to_string(),
            model: named_model
                .clone()
                .unwrap_or_else(|| agents::text(pick, "model").to_string()),
            effort: if named_model
                .as_deref()
                .is_some_and(|model| pick["model"] != model)
            {
                String::new()
            } else {
                agents::text(pick, "effort").to_string()
            },
            note: format!(
                "{words}: {} (named for this thread)",
                named_model
                    .clone()
                    .unwrap_or_else(|| setup::pick_words(pick))
            ),
            models: json!({}),
        }));
    }
    if models.is_empty() {
        return Ok(None);
    }
    // Settings and who did the work belong to the coordinator. The available accounts
    // belong to the computer that will actually run the selected model.
    let most_left = kind["mostLeft"] == true && models.len() > 1;
    let (room, warning) = match Room::read(view, target_flags, &models, &setup["lowUsage"]) {
        Ok(room) => (room, None),
        Err(error) if most_left => return Err(error),
        // Older computers still take a named or in-order start. Say when the list went unchecked.
        Err(error) => (Room(Vec::new()), Some(error.to_string())),
    };
    let ordered = if most_left {
        room.order(&models)
    } else {
        models.clone()
    };
    let source = if let Some(warning) = warning {
        format!("{source}, using list order. {warning}")
    } else if most_left {
        let known = models
            .iter()
            .filter(|pick| room.get(pick).is_some_and(|row| row.rank.is_some()))
            .count();
        if known == 0 {
            format!("{source}, no reset readings available, using list order")
        } else if known < models.len() {
            format!("{source}, most left to use first, models without reset readings last")
        } else {
            format!("{source}, most left to use first")
        }
    } else {
        source.to_string()
    };
    let fixed = ["large", "hard", "simple"]
        .iter()
        .position(|key| kind_id == *key);
    let pick_from = |models: &[Value]| {
        first_with_room(models, &words, &source, &setup["lowUsage"], fixed, &room)
    };
    let mut skipped = Vec::new();
    let mut picked = None;
    if kind["otherProvider"] == true {
        skipped = work_done_by(launch, flags).makers;
        let others: Vec<Value> = ordered
            .iter()
            .filter(|pick| {
                let maker = maker_of(agents::text(pick, "agent"), agents::text(pick, "model"));
                !skipped.contains(&maker)
            })
            .cloned()
            .collect();
        let with_room = others
            .iter()
            .any(|pick| room_flag(&room, pick, true).is_none());
        let by = skipped.join(" and ");
        if skipped.is_empty() {
            picked = pick_from(&ordered).map(|(pick, note)| {
                (pick, format!("{note}; nobody said whose work it is, so no provider was skipped. Name it with --reviews <thread ref|W12> next time"))
            });
        } else if with_room {
            picked =
                pick_from(&others).map(|(pick, note)| (pick, format!("{note}; {by} did the work")));
        } else {
            picked = models.first().map(|pick| {
                let why = if others.is_empty() {
                    "the list has no other provider"
                } else {
                    "no other provider of the list has room"
                };
                (
                    pick.clone(),
                    format!("{words}: {} (first in the list); {by} did the work and {why}. Tell the user in one line", setup::pick_words(pick)),
                )
            });
        }
    }
    let Some((pick, note)) = picked.or_else(|| pick_from(&ordered)) else {
        return Ok(None);
    };
    let text = |name: &str| agents::text(&pick, name).to_string();
    let mut record = json!({
        "models": models,
        "carryOn": setup["carryOn"],
        "kind": agents::text(from, "id"),
    });
    if kind["mostLeft"] == true {
        record["mostLeft"] = json!(true);
    }
    if kind["otherProvider"] == true {
        record[crate::coordinators::work_makers::NOT_BY] = json!(skipped);
    }
    Ok(Some(WorkPick {
        agent: text("agent"),
        model: text("model"),
        effort: text("effort"),
        note,
        models: record,
    }))
}
