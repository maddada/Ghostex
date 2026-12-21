//! `ghostex gbots face|pin|unpin|pause|resume|main|clear-main`: how a GBot shows in the GBots
//! space and its one main chat (server/src/gbots/look.rs).

use serde_json::{json, Value};

use crate::ghostex_cli::{
    args::Flags,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

pub(crate) const LOOK_HELP: &str = "
  ghostex gbots face <bot> (ghost:<eyes|happy|wink|specs|cheek> | emoji:<emoji>)
                                                 Its face in the GBots list (a picture is set
                                                 in GBot Settings > Profile)
  ghostex gbots pin <bot> | unpin <bot>          Keep it at the top of the GBots list
  ghostex gbots pause <bot> | resume <bot>       Pause it: no new chats, no routines
  ghostex gbots main <bot> [--greet]             Open its main chat (the one its row opens)
  ghostex gbots clear-main <bot>                 Close the main chat and start a fresh one
";

pub(crate) fn handles(verb: &str) -> bool {
    matches!(
        verb,
        "face" | "pin" | "unpin" | "pause" | "resume" | "main" | "clear-main"
    )
}

pub(crate) fn run_look(rest: &[String], flags: &Flags) -> CliResult<()> {
    let verb = rest[0].as_str();
    let bot = rest.get(1).cloned().ok_or_else(|| {
        CliError::Other(format!(
            "Name the GBot: ghostex gbots {verb} <bot>. Run `ghostex gbots list` to see them."
        ))
    })?;
    let params = match verb {
        "face" => {
            let face = rest.get(2).cloned().ok_or_else(|| {
                CliError::Other(
                    "Say the face: ghostex gbots face <bot> ghost:happy (or emoji:🦊).".to_string(),
                )
            })?;
            json!({ "op": "setFace", "bot": bot, "face": face })
        }
        "pin" | "unpin" => json!({ "op": "pin", "bot": bot, "pinned": verb == "pin" }),
        "pause" | "resume" => json!({ "op": "pause", "bot": bot, "paused": verb == "pause" }),
        "main" => json!({ "op": "openMain", "bot": bot, "greet": flags.contains("greet") }),
        _ => json!({ "op": "clearMain", "bot": bot }),
    };
    let answer = call_gxserver_rpc("/api/gbots", &params, flags)?;
    if flags.contains("json") {
        print_json(&answer);
        return Ok(());
    }
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_string();
    match verb {
        "face" => println!("Face set to {}.", text(&answer, "face")),
        "pin" => println!("Pinned to the top of the GBots list."),
        "unpin" => println!("Unpinned."),
        "pause" => println!("Paused: it opens no new chats and runs no routines."),
        "resume" => println!("Resumed."),
        _ => println!(
            "{}\t{}",
            text(&answer["chat"], "globalRef"),
            text(&answer["chat"], "title")
        ),
    }
    Ok(())
}
