//! `start-thread --work large|focused|simple`: the agent, model and effort the user set for that
//! kind of work in Settings > Coordinators, with their When usage runs low choice applied, and
//! the computers threads may run on.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User (Q402, Q403): one shared setup in Settings > Coordinators decides the thread models by kind of work and what happens when usage runs low, and Ghostex applies it instead of the coordinator following memory notes. So `start-thread` picks them itself: Switch agent starts new threads on the agent the user named once every usable account of the usual one is low or out, Wait for reset stays on it, and Ask me keeps it and tells the coordinator to ask. Flags the coordinator passes (`--agent`, `--model`, `--effort`) still win: the user named another for this work, or a memory note says this coordinator differs.
//! SEE-ALSO: server/src/coordinators/settings.rs (the shared setup), server/src/coordinators/playbook_chapters.md (chapter `usage`).

use serde_json::Value;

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

/// The usage room flag (`low` or `out`) of the agent a pick runs on, when it has one.
fn room_flag(room: &Value, agent_id: &str) -> Option<String> {
    let provider = usage_room::provider_of(agent_id)?;
    room["agents"]
        .as_array()?
        .iter()
        .find(|row| row["agent"] == provider)
        .and_then(|row| row["flag"].as_str())
        .filter(|flag| matches!(*flag, "low" | "out"))
        .map(str::to_string)
}

/// The pick for `start-thread`: `None` when the coordinator named the agent itself without
/// `--work`, or when this computer's gxserver is too old to keep the shared setup.
pub(super) fn resolve(
    parsed: &ParsedArgs,
    view: &Value,
    flags: &Flags,
) -> CliResult<Option<WorkPick>> {
    let named_agent = flag_text(&parsed.flags, "agent");
    let work = match flag_text(&parsed.flags, "work") {
        Some(work) => work,
        // An agent named without a kind of work: the coordinator's own choice, as before.
        None if named_agent.is_some() => return Ok(None),
        None => "focused".to_string(),
    };
    let (key, words) = kind(&work)?;
    let Ok(settings) = setup::read_settings(flags) else {
        return Ok(None);
    };
    let setup = &settings["setup"];
    let pick = &setup["work"][key];
    let mut agent = agents::text(pick, "agent").to_string();
    if agent.is_empty() {
        return Ok(None);
    }
    let mut model = agents::text(pick, "model").to_string();
    let mut effort = agents::text(pick, "effort").to_string();
    let mut note = format!(
        "{words} work: {} (Settings > Coordinators)",
        setup::pick_words(pick)
    );
    if named_agent.is_none() {
        let room = usage_room::read(view, flags);
        if let Some(flag) = room_flag(&room, &agent) {
            let low = setup["lowUsage"].clone();
            let index = ["large", "hard", "simple"]
                .iter()
                .position(|candidate| *candidate == key)
                .unwrap_or(1);
            let other = &low["otherWork"][index];
            let other_agent = agents::text(other, "agent");
            let state = if flag == "out" { "out of room" } else { "low" };
            match agents::text(&low, "choice") {
                "switch"
                    if !other_agent.is_empty()
                        && room_flag(&room, other_agent).as_deref() != Some("out") =>
                {
                    note = format!(
                        "{words} work: {} because every {} account is {state} (Settings > Coordinators: switch agent). Tell the user in one line.",
                        setup::pick_words(other),
                        agents::text(pick, "agentLabel")
                    );
                    agent = other_agent.to_string();
                    model = agents::text(other, "model").to_string();
                    effort = agents::text(other, "effort").to_string();
                }
                "stay" => {
                    note.push_str(&format!(
                        "; every {} account is {state}, so it waits for the reset (the user's choice). Tell the user in one line.",
                        agents::text(pick, "agentLabel")
                    ));
                }
                _ => {
                    note.push_str(&format!(
                        "; every {} account is {state}: ask the user once whether to use another agent for new work (chapter usage).",
                        agents::text(pick, "agentLabel")
                    ));
                }
            }
        }
    }
    Ok(Some(WorkPick {
        agent,
        model,
        effort,
        note,
    }))
}

/// Refuses a computer the user turned off for threads in Settings > Coordinators (`computer`:
/// the `--computer` name, or `None` for this computer).
pub(super) fn check_computer(computer: Option<&str>, flags: &Flags) -> CliResult<()> {
    let Ok(settings) = setup::read_settings(flags) else {
        return Ok(());
    };
    let rows = settings["computers"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let row = rows.iter().find(|row| match computer {
        Some(name) => agents::text(row, "name").eq_ignore_ascii_case(name),
        None => row["local"] == true,
    });
    if row.is_some_and(|row| row["allowed"] == false) {
        let allowed: Vec<String> = rows
            .iter()
            .filter(|row| row["allowed"] == true)
            .map(|row| agents::text(row, "name").to_string())
            .collect();
        return Err(CliError::Other(format!(
            "The user turned {} off for threads in Settings > Coordinators. Start it on {} (--computer <name>), or ask the user.",
            row.map(|row| agents::text(row, "name").to_string())
                .unwrap_or_default(),
            if allowed.is_empty() {
                "another computer".to_string()
            } else {
                allowed.join(" or ")
            }
        )));
    }
    Ok(())
}
