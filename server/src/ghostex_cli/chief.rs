//! `ghostex chief`: Chief, the Ghostex-wide coordinator (server/src/chief/).
//!
//! - `status [--computer <name>] [--json]`: whether Chief is on, its session and its agent.
//! - `guide`: the playbook Chief follows.
//! - `open [--agent <id>]`, `new-chat`, `handoff`, `set-agent <id> [--model <m>] [--effort <e>]`:
//!   the user's own terminal only; a session's token is refused (gxserver checks it).
//! - `send [--computer <name>] "<text>"`: a message to this computer's Chief, or another
//!   computer's, the way `ghostex agents send` delivers it.
//! - `design-theme [--json]`: opens Chief with the theme-design request (Settings > Themes' AI
//!   card); `theme-artist [--json]`: who would draw its artwork (server/src/chief/theme_design.rs).

use serde_json::{json, Value};

use super::{
    args::{parse_args, Flags},
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

const HELP: &str =
    "Ghostex AI: the Ghostex-wide coordinator, pinned at the top of the sidebar.

USAGE
  ghostex chief status [--computer <name>] [--json]
  ghostex chief guide
  ghostex chief open [--agent <agent-id>] [--json]
  ghostex chief new-chat [--json]
  ghostex chief handoff [--agent <agent-id>] [--dry-run] [--json]
  ghostex chief set-agent <agent-id> [--model <model>] [--effort <level>]
                          [--ask [--stop-working] [--new-chat]] [--json]
  ghostex chief send [--computer <name>] \"<text>\"
  ghostex chief design-theme [--json]
  ghostex chief theme-artist [--json]

status shows which session Ghostex AI is and which agent runs it.
guide prints the playbook Ghostex AI follows. open starts Ghostex AI (the first time
only) on --agent, or on your default agent (Settings > Agents) when you name none, with the
model picked for it; its first message waits for Start in its chat; new-chat starts it fresh, keeping its memory and
threads; set-agent gives its chat to another agent, which goes on in the same
chat (what its agent is doing stops; with --ask it is refused instead until you
add --stop-working); handoff starts a new chat on another agent once nothing is
waiting to be sent in its chat. Only you can run those four: in
a terminal outside Ghostex (a terminal tab inside Ghostex counts as an agent's),
or from Ghostex AI's menu in the sidebar. send
messages Ghostex AI (another computer's with --computer), which is how Ghostex AI on one
computer hands work to Ghostex AI on another. design-theme opens Ghostex AI to
design a theme with you, as the card at the top of Settings > Themes does: it
asks what you want, draws the artwork with Codex or Gemini when you have one
(otherwise in code) and applies matching colours. theme-artist says which.
";

pub(crate) fn run(args: &[String]) -> CliResult<()> {
    if args.is_empty()
        || args
            .iter()
            .any(|arg| arg == "-h" || arg == "--help" || arg == "help")
    {
        print!("{HELP}");
        return Ok(());
    }
    let sub = args[0].as_str();
    let rest = &args[1..];
    if !matches!(sub, "status" | "guide" | "send") {
        super::computers::refuse_other_computer(rest, &format!("ghostex chief {sub}"))?;
    } else {
        super::computers::explicit_computer_arg(rest)?;
    }
    let parsed = parse_args(rest);
    let flags = target_flags(&parsed.flags);
    let json_output = parsed.flags.truthy("json");
    match args[0].as_str() {
        "status" => {
            let status = call_chief("status", json!({}), &flags)?;
            if json_output {
                print_json(&status);
            } else {
                print_status(&status);
            }
            Ok(())
        }
        "guide" => {
            let guide = call_chief("guide", json!({}), &flags)?;
            print!("{}", guide["guide"].as_str().unwrap_or_default());
            Ok(())
        }
        "open" => change(
            "open",
            json!({ "agentId": parsed.flags.text("agent") }),
            &flags,
            json_output,
        ),
        "new-chat" => change("newChat", json!({}), &flags, json_output),
        "handoff" => {
            let dry_run = parsed.flags.truthy("dryRun");
            let result = call_chief(
                "handoff",
                json!({
                    "agentId": parsed.flags.text("agent"),
                    "dryRun": dry_run,
                }),
                &flags,
            )?;
            if json_out_flag(json_output, &result) {
                return Ok(());
            }
            if dry_run {
                println!(
                    "Pinned Chief handoff dry run: {} -> agent {} (role:chief, open items: {}, threads: {})",
                    result.pointer("/current/globalRef").and_then(Value::as_str).unwrap_or("-"),
                    result["targetAgentId"].as_str().unwrap_or("-"),
                    result.pointer("/counts/openWorkItems").and_then(Value::as_u64).unwrap_or(0),
                    result.pointer("/counts/localThreads").and_then(Value::as_u64).unwrap_or(0),
                );
            } else {
                println!(
                    "Pinned Chief handed off: {} -> {} (role:chief)",
                    result
                        .pointer("/previous/globalRef")
                        .and_then(Value::as_str)
                        .unwrap_or("-"),
                    result
                        .pointer("/chief/globalRef")
                        .and_then(Value::as_str)
                        .unwrap_or("-"),
                );
            }
            Ok(())
        }
        "design-theme" => {
            // Its first open creates Chief's session, which can take longer than the usual 15 s
            // wait; gxserver drops a request whose caller stopped waiting, so the prompt was lost.
            let mut flags = flags;
            flags.insert_text("timeout", "60000");
            change("designTheme", json!({}), &flags, json_output)
        }
        "theme-artist" => {
            let artist = call_chief("themeArtist", json!({}), &flags)?;
            if json_output {
                print_json(&artist);
            } else {
                // The card's `note` names every way the artwork can be drawn; this verb says which.
                match artist["artist"].as_str().unwrap_or_default() {
                    "codex" => println!("Codex draws the artwork with your Codex account."),
                    "gemini" => println!("Gemini draws the artwork with your Antigravity sign-in."),
                    "code" => println!("Ghostex AI draws the artwork in code."),
                    _ => println!("{}", artist["note"].as_str().unwrap_or_default()),
                }
            }
            Ok(())
        }
        "set-agent" => {
            let agent = parsed
                .rest
                .first()
                .cloned()
                .or_else(|| parsed.flags.text("agent"))
                .ok_or_else(|| {
                    CliError::Other(
                        "Name the agent: ghostex chief set-agent <agent-id> (ghostex chief status lists them).".into(),
                    )
                })?;
            // The chat waits for the agent to be up, longer than the usual 15 s.
            let mut flags = flags;
            flags.insert_text("timeout", "90000");
            let mut picked = json!({
                "agentId": agent,
                "agentModel": parsed.flags.text("model"),
                "agentEffort": parsed.flags.text("effort"),
            });
            // The phone asks first when this says the agent is working, or needs a new chat.
            if parsed.flags.truthy("ask") {
                picked["stopWorking"] = json!(parsed.flags.truthy("stopWorking"));
                picked["newChat"] = json!(parsed.flags.truthy("newChat"));
            }
            match change("setAgent", picked, &flags, json_output) {
                // With --ask --json this is an answer, not a failure: the phone turns it into its
                // question.
                Err(CliError::Rpc { message, response })
                    if json_output
                        && parsed.flags.truthy("ask")
                        && matches!(
                            response["error"].as_str(),
                            Some("agentWorking" | "agentNeedsNewChat")
                        ) =>
                {
                    print_json(&json!({
                        "status": "asks",
                        "reason": response["error"],
                        "message": message,
                    }));
                    Ok(())
                }
                other => other,
            }
        }
        "send" => send(&parsed.rest, &parsed.flags, &flags),
        other => Err(CliError::Other(format!(
            "Unknown chief command: {other}. See ghostex chief --help."
        ))),
    }
}

fn json_out_flag(json_output: bool, value: &Value) -> bool {
    if json_output {
        print_json(value);
        true
    } else {
        false
    }
}

/// `--server` and `--computer` pass through to the gxserver call.
fn target_flags(flags: &Flags) -> Flags {
    let mut result = Flags::default();
    for key in ["server", "computer"] {
        if let Some(value) = flags.string_value(key) {
            result.insert_text(key, value);
        }
    }
    result
}

fn call_chief(op: &str, mut params: Value, flags: &Flags) -> CliResult<Value> {
    params["op"] = json!(op);
    call_gxserver_rpc("/api/chief", &params, flags)
}

fn change(op: &str, params: Value, flags: &Flags, json_output: bool) -> CliResult<()> {
    let result = call_chief(op, params, flags)?;
    if json_output {
        print_json(&result);
        return Ok(());
    }
    let chief = &result["chief"];
    let text = |key: &str| chief[key].as_str().unwrap_or_default().to_string();
    match result["status"].as_str() {
        Some("existing") => println!(
            "Ghostex AI is already running on {} ({}:{}).",
            text("agentId"),
            text("projectId"),
            text("sessionId")
        ),
        Some("switched") => println!(
            "Ghostex AI runs on {} now, in the same chat.",
            text("agentId")
        ),
        Some("replaced") => println!(
            "Ghostex AI started a new chat on {}; its memory and threads came along.",
            text("agentId")
        ),
        _ => println!(
            "Ghostex AI started on {}{}. Its first message waits for Start in its chat.",
            text("agentId"),
            chief["model"]["model"]
                .as_str()
                .map(|model| format!(
                    " ({model}{})",
                    chief["model"]["effort"]
                        .as_str()
                        .map(|effort| format!(", {effort}"))
                        .unwrap_or_default()
                ))
                .unwrap_or_default()
        ),
    }
    Ok(())
}

fn print_status(status: &Value) {
    if status["enabled"].as_bool() != Some(true) {
        println!("Ghostex AI is turned off. Turn it on in Settings > Extensions.");
        return;
    }
    match status.get("chief").filter(|chief| chief.is_object()) {
        Some(chief) => println!(
            "Ghostex AI runs on {} ({}).",
            chief["agentId"].as_str().unwrap_or_default(),
            status["globalRef"].as_str().unwrap_or_default()
        ),
        None => {
            match status["defaultAgentId"].as_str() {
                Some(agent) => println!("Ghostex AI hasn't been opened yet. `ghostex chief open` starts it on your default agent, {agent} (or pick one with --agent <agent-id>)."),
                None => println!("Ghostex AI hasn't been opened yet. Pick its agent with: ghostex chief open --agent <agent-id>"),
            }
            let agents: Vec<&str> = status["agents"]
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .filter_map(|row| row["agentId"].as_str())
                        .collect()
                })
                .unwrap_or_default();
            if !agents.is_empty() {
                println!("Agents it can run on: {}", agents.join(", "));
            }
        }
    }
}

/// Finds the target computer's Chief and messages it with `ghostex agents send`.
fn send(rest: &[String], raw: &Flags, flags: &Flags) -> CliResult<()> {
    let text = rest.join(" ");
    if text.trim().is_empty() {
        return Err(CliError::Other(
            "Write the message: ghostex chief send [--computer <name>] \"<text>\".".into(),
        ));
    }
    let status = call_chief("status", json!({}), flags)?;
    let where_ = raw
        .string_value("computer")
        .map(|name| format!(" on {name}"))
        .unwrap_or_default();
    if status["enabled"].as_bool() != Some(true) {
        return Err(CliError::Other(format!(
            "Ghostex AI{where_} is turned off."
        )));
    }
    let reference = status["globalRef"]
        .as_str()
        .filter(|reference| !reference.is_empty())
        .ok_or_else(|| {
            CliError::Other(format!(
                "Ghostex AI{where_} hasn't been opened yet, so there is no one to send to."
            ))
        })?
        .to_string();
    let mut args = vec!["send".to_string(), reference, text];
    if let Some(server) = raw.string_value("server") {
        args.push("--server".into());
        args.push(server.to_string());
    }
    super::agents::run(&args)
}
