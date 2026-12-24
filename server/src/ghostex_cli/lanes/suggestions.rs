//! `ghostex lanes suggestions`: the merges Flow suggests, and the user's answer to them.

use ghostex_gx_core::flow_lanes::{FlowNames, FlowSuggestedLane, FlowSuggestion};
use serde_json::{json, Value};

use crate::ghostex_cli::args::{multi_value_flag, ParsedArgs};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{CliError, CliResult};

use super::change::request;
use super::load::load;

pub(super) fn run(args: &[String], parsed: &ParsedArgs) -> CliResult<()> {
    let loaded = load()?;
    let suggestions = loaded.document.flow_suggestions(&loaded.list);
    let yes = multi_value_flag(args, &["yes"]);
    let no = multi_value_flag(args, &["no"]);
    let later = multi_value_flag(args, &["later"]);
    if yes.is_empty() && no.is_empty() && later.is_empty() {
        print(&suggestions, parsed.flags.truthy("json"));
        return Ok(());
    }
    let mut names = FlowNames::new();
    for id in yes.iter().chain(&no).chain(&later) {
        let suggestion = suggestions
            .iter()
            .find(|suggestion| suggestion.id == *id)
            .ok_or_else(|| {
                CliError::Other(format!(
                    "There is no suggestion {id} any more. Run `ghostex lanes suggestions`."
                ))
            })?;
        names.extend(suggestion.names());
    }
    request(
        json!({ "suggestions": { "yes": yes, "no": no, "later": later }, "names": names }),
        &parsed.flags,
    )
}

fn print(suggestions: &[FlowSuggestion], json: bool) {
    if json {
        let lane = |lane: &FlowSuggestedLane| json!({ "id": lane.id, "name": lane.name, "chats": lane.chats });
        let suggestions: Vec<Value> = suggestions
            .iter()
            .map(|suggestion| {
                json!({
                    "id": suggestion.id,
                    "into": lane(&suggestion.into),
                    "lanes": suggestion.lanes.iter().map(lane).collect::<Vec<_>>(),
                    "why": suggestion.why,
                })
            })
            .collect();
        print_json(&json!({ "ok": true, "suggestions": suggestions }));
        return;
    }
    if suggestions.is_empty() {
        println!("Flow has no lanes to suggest merging.");
        return;
    }
    println!("Lanes Flow thinks belong together:");
    for suggestion in suggestions {
        let lanes: Vec<&str> = suggestion
            .lanes
            .iter()
            .map(|lane| lane.name.as_str())
            .collect();
        println!(
            "{}  {} into {}{}",
            suggestion.id,
            lanes.join(", "),
            suggestion.into.name,
            match suggestion.why.is_empty() {
                true => String::new(),
                false => format!("  ({})", suggestion.why),
            }
        );
    }
    println!("Merge one: ghostex lanes suggestions --yes <id>. Never suggest it again: --no <id>. Ask again another day: --later <id>.");
}
