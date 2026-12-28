//! `ghostex tools`: what each project's chats may always run through Ghostex's own tools, and
//! taking it back. `ghostex tools mcp` is the tool server itself (server/agent-tools/src/tools.rs), which
//! Ghostex starts with a Native chat's agent.

use serde_json::{json, Value};

use super::args::parse_args;
use super::output::print_json;
use super::rpc::{call_gxserver_rpc, CliError, CliResult};

const HELP: &str =
    "Agents in Native chats have Ghostex's commands as tools. Reading, showing you something and
keeping track of the chat's own work run without asking. Anything else asks you first, unless the
chat skips permissions, and \"Always allow in this project\" on that card is kept here.

USAGE
  ghostex tools allowed [--project-id <id>] [--json]   List what each project always allows
  ghostex tools forget <number> --project-id <id>      Ask again for one of them
  ghostex tools forget --all --project-id <id>         Ask again for all of them
";

pub(super) fn run(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let verb = parsed.rest.first().map(String::as_str);
    if parsed.flags.truthy("help")
        || parsed.flags.truthy("h")
        || matches!(verb, None | Some("help"))
    {
        print!("{HELP}");
        return Ok(());
    }
    if verb == Some("mcp") {
        let cli = super::launchers::running_program()?;
        super::launchers::become_agent_tools(&[
            "tools".as_ref(),
            "mcp".as_ref(),
            "--cli".as_ref(),
            cli.as_os_str(),
        ]);
        ghostex_agent_tools::tools::run(cli);
        return Ok(());
    }
    let mut params = json!({});
    if let Some(project) = parsed.flags.text("projectId") {
        params["projectId"] = json!(project);
    }
    match verb {
        Some("allowed" | "list") => {}
        Some("forget") => {
            params["op"] = json!("forget");
            match parsed.rest.get(1) {
                Some(number) => {
                    let number: u64 = number.parse().map_err(|_| {
                        CliError::Other(format!(
                            "{number} is not a number from `ghostex tools allowed`."
                        ))
                    })?;
                    params["number"] = json!(number);
                }
                None if parsed.flags.truthy("all") => {}
                None => {
                    return Err(CliError::Other(
                        "Say which one by its number from `ghostex tools allowed`, or --all."
                            .to_string(),
                    ))
                }
            }
        }
        Some(other) => {
            return Err(CliError::Other(format!(
                "Unknown tools command \"{other}\". Use allowed or forget."
            )))
        }
        None => {}
    }
    let result = call_gxserver_rpc("/api/ghostexToolRules", &params, &parsed.flags)?;
    if parsed.flags.truthy("json") {
        print_json(&result);
        return Ok(());
    }
    let projects = result["projects"].as_array().cloned().unwrap_or_default();
    if projects.is_empty() {
        println!("No project always allows anything.");
    }
    for project in projects {
        let (id, name) = (
            project["projectId"].as_str().unwrap_or_default(),
            project["name"].as_str().unwrap_or_default(),
        );
        println!("{name} ({id})");
        let allowed = project["allowed"].as_array().cloned().unwrap_or_default();
        if allowed.is_empty() {
            println!("  Nothing is always allowed.");
        }
        for (index, rule) in allowed.iter().enumerate() {
            println!("  {}. {}", index + 1, first_line(&rule["command"]));
        }
    }
    Ok(())
}

fn first_line(command: &Value) -> String {
    let command = command.as_str().unwrap_or_default();
    match command.split_once('\n') {
        Some((line, _)) => format!("{line} …"),
        None => command.to_string(),
    }
}
