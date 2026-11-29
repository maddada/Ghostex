//! `ghostex acp-agents`: saves, lists and removes local ACP commands, each a Native agent
//! (`acp-<id>`) that Chat View starts through `ghostex acp-host`.
//! SEE-ALSO: server/src/acp/local_command.rs (the store and the spec built from it).

use serde_json::json;

use crate::acp::local_command;
use crate::ghostex_cli::args::parse_args;
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{CliError, CliResult};

fn usage() -> &'static str {
    "Ghostex ACP agents - run any agent that speaks ACP from a command on this computer

Usage:
  ghostex acp-agents list [--json]
  ghostex acp-agents add --name <name> --command \"<command>\" [--id <id>] [--json]
  ghostex acp-agents remove <id> [--json]

The command is how you start the agent in ACP mode, for example \"my-agent acp\" or
\"MY_KEY_FILE=~/.key npx some-agent --acp\". It is saved on this computer only. A saved agent
starts with `ghostex create-agent acp-<id> --project-id <id>` and runs only in Chat View. You can
also add one in Settings > Agents > Add custom agent, with Works like set to Any ACP agent."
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
            let id = parsed
                .flags
                .text("id")
                .unwrap_or_else(|| local_command::id_from_name(&name));
            let saved = local_command::save(&id, &name, &command).map_err(CliError::Other)?;
            let agent_id = local_command::family_for_id(&saved.id);
            if json_output {
                print_json(
                    &json!({ "ok": true, "id": saved.id, "agentId": agent_id, "name": saved.name }),
                );
            } else {
                println!(
                    "Saved {}. Start it with: ghostex create-agent {agent_id} --project-id <id>",
                    saved.name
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
            let removed = local_command::remove(&id).map_err(CliError::Other)?;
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
