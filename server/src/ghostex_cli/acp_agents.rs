//! `ghostex acp-agents`: saves, lists and removes local ACP commands, each a Native agent
//! (`acp-<id>`) that Chat View starts through `ghostex acp-host`.
//! SEE-ALSO: server/src/acp/local_command.rs (the store and the spec built from it).

use serde_json::json;

use crate::acp::local_command;
use crate::ghostex_cli::args::parse_args;
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

fn usage() -> &'static str {
    "Ghostex ACP agents - run any agent that speaks ACP from a command on this computer

Usage:
  ghostex acp-agents list [--json]
  ghostex acp-agents add --name <name> --command \"<command>\" [--id <id>] [--replace] [--json]
  ghostex acp-agents remove <id> [--json]

The command is how you start the agent in ACP mode, for example \"my-agent acp\" or
\"MY_KEY_FILE=/home/me/.key npx some-agent --acp\". It runs without a shell, so write paths in
full: `~` and `$VARIABLES` are not expanded. It is saved on this computer only, and only you can
add or remove one (an agent can't). `--replace` changes an id that is already saved. A saved
agent starts with `ghostex create-agent acp-<id> --project-id <id>` and runs only in Chat View.
You can also add one in Settings > Agents > Add custom agent, with Works like set to Any ACP
agent."
}

pub fn acp_agents_command(args: &[String]) -> CliResult<()> {
    if args.is_empty() || args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{}", usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    let json_output = parsed.flags.truthy("json");
    let action = parsed.rest.first().map(String::as_str).unwrap_or("");
    match action {
        "list" | "ls" => {
            let commands = local_command::list();
            if json_output {
                print_json(&json!({
                    "agents": commands
                        .iter()
                        .map(|c| json!({
                            "id": c.id,
                            "agentId": local_command::family_for_id(&c.id),
                            "name": c.name,
                            "command": c.command,
                            "addedAt": c.added_at,
                        }))
                        .collect::<Vec<_>>(),
                }));
            } else if commands.is_empty() {
                println!("No ACP agents saved. Add one with: ghostex acp-agents add --name <name> --command \"<command>\"");
            } else {
                for c in commands {
                    println!(
                        "{}  {}  {}",
                        local_command::family_for_id(&c.id),
                        c.name,
                        c.command
                    );
                }
            }
            Ok(())
        }
        "add" => {
            let name = parsed.flags.text("name").ok_or_else(|| {
                CliError::Other(format!("Give the agent a --name.\n\n{}", usage()))
            })?;
            let command = parsed.flags.text("command").ok_or_else(|| {
                CliError::Other(format!("Give the agent's --command.\n\n{}", usage()))
            })?;
            let mut params = json!({
                "action": "add",
                "name": name,
                "command": command,
                "replace": parsed.flags.truthy("replace"),
            });
            if let Some(id) = parsed.flags.text("id") {
                params["id"] = json!(id);
            }
            let saved = call_gxserver_rpc(
                crate::acp::local_command_api::ACP_AGENTS_ENDPOINT,
                &params,
                &parsed.flags,
            )?;
            let saved_id = saved
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let saved_name = saved
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(&name)
                .to_string();
            let agent_id = local_command::family_for_id(&saved_id);
            if json_output {
                print_json(
                    &json!({ "ok": true, "id": saved_id, "agentId": agent_id, "name": saved_name }),
                );
            } else {
                println!(
                    "Saved {saved_name}. Start it with: ghostex create-agent {agent_id} --project-id <id>"
                );
            }
            Ok(())
        }
        "remove" | "rm" => {
            let id = parsed
                .rest
                .get(1)
                .map(|id| id.trim().trim_start_matches("acp-").to_string())
                .ok_or_else(|| {
                    CliError::Other(format!("Name the agent to remove.\n\n{}", usage()))
                })?;
            let removed = call_gxserver_rpc(
                crate::acp::local_command_api::ACP_AGENTS_ENDPOINT,
                &json!({ "action": "remove", "id": id }),
                &parsed.flags,
            )?
            .get("removed")
            .and_then(serde_json::Value::as_bool)
                == Some(true);
            if json_output {
                print_json(&json!({ "ok": removed, "id": id }));
            } else if removed {
                println!("Removed acp-{id}.");
            } else {
                return Err(CliError::Other(format!("No ACP agent with id {id}.")));
            }
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown acp-agents action: {other}\n\n{}",
            usage()
        ))),
    }
}
