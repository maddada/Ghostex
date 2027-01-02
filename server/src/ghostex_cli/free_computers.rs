//! Which computers are free, for `ghostex computers` and every command that starts an agent:
//! `--computer auto` picks the free one with the most room, and a refused start says which ones
//! are free. The readings, rules and words are gxserver's (`/api/listComputerStates`,
//! server/src/free_computers/).

use serde_json::{json, Value};

use super::args::Flags;
use super::rpc::{call_gxserver_rpc, CliError, CliResult};

pub(crate) const AUTO: &str = crate::coordinators::AUTO_COMPUTER;

/// Added to the brief of work started with `--light`.
pub(crate) const LIGHT_LINE: &str = "Light work only: the user may be using this computer. Read and write, but run no builds, tests or other heavy commands here. If the task turns out to need one, stop and say so in your report.";

/// What this start says about itself (`startCheck`, free_computers/start.rs in gxserver).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Kind {
    /// `--light`: reading and writing only.
    pub(crate) light: bool,
    /// `--install-release`: puts an official Ghostex release on the computer, which the user
    /// asked for on all of theirs.
    pub(crate) release_install: bool,
}

impl Kind {
    pub(crate) fn param(self) -> Value {
        json!({ "light": self.light, "releaseInstall": self.release_install })
    }
}

/// Every computer with its newest reading, asked now. `local` reaches this computer's gxserver.
/// `None` from a gxserver older than this.
pub(crate) fn states(local: &Flags) -> Option<Vec<Value>> {
    states_for(local, &Value::Null)
}

/// [`states`] by the rules that count for `coordinator`, its row with `projectId` and `sessionId`.
pub(crate) fn states_for(local: &Flags, coordinator: &Value) -> Option<Vec<Value>> {
    let mut flags = local.clone();
    flags.0.remove("computer");
    let params = json!({ "coordinator": {
        "projectId": coordinator["projectId"],
        "sessionId": coordinator["sessionId"],
    } });
    call_gxserver_rpc(crate::free_computers::LIST_ENDPOINT, &params, &flags)
        .ok()?
        .get("computers")?
        .as_array()
        .cloned()
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

/// The flags that reach a row's computer from here.
pub(crate) fn flags_for(row: &Value, local: &Flags) -> Flags {
    let mut flags = local.clone();
    flags.0.remove("computer");
    if row["local"] != true {
        flags.0.remove("server");
        flags.insert_text("computer", text(row, "serverId"));
    }
    flags
}

/// The computers this work could start on by itself, the one with the most room first: the free
/// ones, then, for light work, the ones in use.
fn candidates(states: &[Value], light: bool) -> Vec<&Value> {
    let mut rows: Vec<&Value> = states
        .iter()
        .filter(|row| row["free"] == true || (light && row["newWork"] == "light"))
        .collect();
    let room = |row: &Value| row["room"].as_f64().unwrap_or(0.0);
    rows.sort_by(|a, b| {
        (b["free"] == true)
            .cmp(&(a["free"] == true))
            .then(room(b).total_cmp(&room(a)))
    });
    rows
}

/// Picks the computer for `--computer auto`: of the free ones, the one with the most room that
/// `fits` (it has the project, and the agent can start there). The answer is what `fits` gave.
pub(crate) fn pick<T>(
    states: Option<&[Value]>,
    light: bool,
    mut fits: impl FnMut(&Value) -> CliResult<T>,
) -> CliResult<(Value, T)> {
    let Some(states) = states else {
        return Err(CliError::Other(
            "This computer's Ghostex can't tell which computers are free yet. Update it, or name a computer.".into(),
        ));
    };
    let mut misses = Vec::new();
    for row in candidates(states, light) {
        match fits(row) {
            Ok(found) => return Ok((row.clone(), found)),
            Err(error) => misses.push(format!("{}: {error}", text(row, "name"))),
        }
    }
    let mut lines = vec!["Not started. No computer is free for this now.".to_string()];
    lines.extend(misses);
    lines.extend(
        states
            .iter()
            .filter(|row| row["free"] != true && !(light && row["newWork"] == "light"))
            .map(|row| format!("{}: {}", text(row, "name"), why_not(row))),
    );
    Err(CliError::Other(lines.join("\n")))
}

fn why_not(row: &Value) -> String {
    match text(row, "reason") {
        "your rule" => "set to Never".to_string(),
        _ => text(row, "line").to_string(),
    }
}

/// A refused start with the computers that are free instead, or the error as it was.
pub(crate) fn with_free_ones<T>(
    error: CliError,
    states: Option<&[Value]>,
    mut fits: impl FnMut(&Value) -> CliResult<T>,
) -> CliError {
    let message = error.to_string();
    if !message.contains("Not started. ") || message.contains("\nFree now") {
        return error;
    }
    let free: Vec<&str> = candidates(states.unwrap_or_default(), false)
        .into_iter()
        .filter(|row| fits(row).is_ok())
        .map(|row| text(row, "name"))
        .collect();
    CliError::Other(if free.is_empty() {
        format!("{message}\nNo other computer with this project is free now.")
    } else {
        format!(
            "{message}\nFree now, with this project: {}.",
            free.join(", ")
        )
    })
}

/// "Free, away since 14:46, the most room": why auto took this one.
pub(crate) fn why(row: &Value) -> String {
    let line = text(row, "line");
    if row["free"] == true {
        // This computer is set to Always: it is picked whether or not somebody uses it.
        if row["rule"] == "always" {
            "free by your rule, with the most room".to_string()
        } else {
            format!("{}, with the most room", line.to_lowercase())
        }
    } else {
        format!("{}, light work only", line.to_lowercase())
    }
}
