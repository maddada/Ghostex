//! `start-thread --work large|focused|simple`: the agent, model and effort the user set for that
//! kind of work in Settings > Coordinators, with their When usage runs low choice applied, and
//! the computers threads may run on.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User (Q402, Q403): one shared setup in Settings > Coordinators decides the thread models by kind of work and what happens when usage runs low, and Ghostex applies it instead of the coordinator following memory notes. So `start-thread` picks them itself: Switch agent starts new threads on the agent the user named once every usable account of the usual one is low or out, Wait for reset stays on it, and Ask me keeps it and tells the coordinator to ask. Flags the coordinator passes (`--agent`, `--model`, `--effort`) still win: the user named another for this work, or a memory note says this coordinator differs.
//! CDXC:Coordinators 2026-12-31 DECISION:
//! The token usage review kept Opus 5.6 at high effort as the user's default and allowed the coordinator to choose a lighter model or effort for routine work. Those choices apply to the launch, without saving a different default.
//! A kind of work or a Control panel case that names several models starts on the first with room (CDXC:Coordinators 2027-01-01 in server/src/coordinators/setup_lineup.rs); the choice for low usage counts once none has.
//! SEE-ALSO: server/src/coordinators/settings.rs (the shared setup), server/src/coordinators/playbook_chapters.md (chapter `usage`).

use serde_json::{json, Value};

use super::command::flag_text;
use super::{setup, usage_room};
use crate::ghostex_cli::{
    agents,
    args::{Flags, ParsedArgs},
    rpc::{CliError, CliResult},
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

/// The setup key and words of a `--work` value.
fn kind(work: &str) -> CliResult<(&'static str, &'static str)> {
    match work.trim().to_ascii_lowercase().as_str() {
        "large" => Ok(("large", "large")),
        "focused" | "hard" => Ok(("hard", "focused")),
        "simple" | "small" => Ok(("simple", "simple")),
        other => Err(CliError::Other(format!(
            "--work is large, focused or simple, not \"{other}\"."
        ))),
    }
}

/// Why nothing new should start on `pick` now (`low` or `out`), when its agent's accounts are read.
/// `own` counts the model's own limit as well (Fable's), which the next model of a list gets around.
fn room_flag(room: &Value, pick: &Value, own: bool) -> Option<String> {
    Some(room_state(room, pick, own)?.0)
}

/// [`room_flag`] with what the summary knows of when there is room again: `{ until, signedOut }`.
fn room_state(room: &Value, pick: &Value, own: bool) -> Option<(String, Value)> {
    let provider = usage_room::provider_of(agents::text(pick, "agent"))?;
    let row = room["agents"]
        .as_array()?
        .iter()
        .find(|row| row["agent"] == provider)?;
    let model = agents::text(pick, "model").to_lowercase();
    // Antigravity's own flag is Gemini's; its Claude and GPT models share the "Claude/GPT" limit
    // (accounts/usage_only `window_counts`).
    let shared =
        provider == "antigravity" && ["claude", "gpt"].iter().any(|name| model.contains(name));
    row["flag"]
        .as_str()
        .filter(|flag| !shared && matches!(*flag, "low" | "out"))
        .map(|flag| {
            let why = json!({ "until": row["roomAt"], "signedOut": row["signedOut"] });
            (flag.to_string(), why)
        })
        .or_else(|| {
            row["modelFlags"]
                .as_object()
                .filter(|_| own || shared)?
                .iter()
                .find(|(name, _)| {
                    let name = name.to_lowercase();
                    let mut parts = name.split('/').map(str::trim);
                    parts.any(|part| !part.is_empty() && model.contains(part))
                })
                .and_then(|(name, flag)| {
                    let why = json!({ "until": row["modelRoomAt"][name], "signedOut": false });
                    Some((flag.as_str()?.to_string(), why))
                })
        })
}

/// The models of the shared setup that new threads skip now, for Settings > Coordinators' Thread
/// models: `[{ agent, model, until, signedOut }]`, from the accounts as Ghostex keeps them
/// (`roster` with `cachedOnly`). The same rule as `start-thread --work`, so a row never says
/// "No room" for a model that would get the thread.
pub(crate) fn models_without_room(setup: &Value, roster: &Value) -> Vec<Value> {
    let room = usage_room::summarize(&Value::Null, roster, chrono::Utc::now());
    let mut found: Vec<Value> = Vec::new();
    for key in ["large", "hard", "simple"] {
        for pick in setup::models_of(setup, key) {
            let same = |row: &Value| row["agent"] == pick["agent"] && row["model"] == pick["model"];
            if found.iter().any(same) {
                continue;
            }
            if let Some((_, mut row)) = room_state(&room, &pick, true) {
                row["agent"] = pick["agent"].clone();
                row["model"] = pick["model"].clone();
                found.push(row);
            }
        }
    }
    found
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
    kind_index: usize,
    room: &Value,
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
    let other = &low["otherWork"][kind_index];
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

/// The pick for `start-thread`: `None` when the coordinator named the agent itself without
/// `--work`, or when no shared pick is configured. `case` is the Control panel case with models of
/// its own, which goes before the kind of work's list.
pub(super) fn resolve(
    parsed: &ParsedArgs,
    view: &Value,
    flags: &Flags,
    case: Option<&Value>,
) -> CliResult<Option<WorkPick>> {
    let named_agent = flag_text(&parsed.flags, "agent").filter(|_| case.is_none());
    let work = match flag_text(&parsed.flags, "work") {
        Some(work) => work,
        // An agent named without a kind of work: the coordinator's own choice, as before.
        None if named_agent.is_some() => return Ok(None),
        None => "focused".to_string(),
    };
    let (key, words) = kind(&work)?;
    let settings = setup::read_settings(flags)?;
    let setup = &settings["setup"];
    let index = ["large", "hard", "simple"]
        .iter()
        .position(|candidate| *candidate == key)
        .unwrap_or(1);
    let (models, words, source) = match case {
        Some(case) => (
            case_models(case, &settings["agents"]),
            format!("case \"{}\"", agents::text(case, "rule")),
            "Control panel",
        ),
        None => (
            setup::models_of(setup, key),
            format!("{words} work"),
            "Settings > Coordinators",
        ),
    };
    if models.is_empty() {
        return Ok(None);
    }
    let room = if named_agent.is_none() {
        usage_room::read(view, flags)
    } else {
        Value::Null
    };
    let Some((pick, note)) =
        first_with_room(&models, &words, source, &setup["lowUsage"], index, &room)
    else {
        return Ok(None);
    };
    let text = |name: &str| agents::text(&pick, name).to_string();
    let mut record = json!({ "models": models, "carryOn": setup["carryOn"] });
    if case.is_none() {
        record["kind"] = json!(key);
    }
    Ok(Some(WorkPick {
        agent: text("agent"),
        model: text("model"),
        effort: text("effort"),
        note,
        models: record,
    }))
}

/// The models of a case with the names Settings has for them.
fn case_models(case: &Value, agents_here: &Value) -> Vec<Value> {
    std::iter::once(case)
        .chain(case["then"].as_array().into_iter().flatten())
        .map(|model| {
            let mut pick = json!({
                "agent": model["agent"],
                "model": model["model"],
                "effort": model["effort"],
            });
            let agent = agents_here
                .as_array()
                .into_iter()
                .flatten()
                .find(|agent| agent["agentId"] == model["agent"]);
            pick["agentLabel"] = agent
                .map_or(&model["agent"], |agent| &agent["name"])
                .clone();
            let row = agent
                .and_then(|agent| agent["models"].as_array())
                .and_then(|rows| rows.iter().find(|row| row["value"] == model["model"]));
            pick["modelLabel"] = row.map_or(&model["model"], |row| &row["label"]).clone();
            pick["effortLabel"] = row
                .and_then(|row| row["efforts"].as_array())
                .and_then(|rows| rows.iter().find(|row| row["value"] == model["effort"]))
                .map_or(&model["effort"], |row| &row["label"])
                .clone();
            pick
        })
        .collect()
}
