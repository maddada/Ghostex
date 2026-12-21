//! `ghostex reminder`: an agent sets a reminder for itself; gxserver puts the message into its
//! session when it is due (server/src/automations/reminders.rs).

use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::{parse_args, ParsedArgs};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};
use crate::ghostex_cli::{notify, selector, usage};

const REMINDERS_ENDPOINT: &str = "/api/agentReminders";

pub fn reminder_command(args: &[String]) -> CliResult<()> {
    let subcommand = args.first().map(String::as_str).unwrap_or("help");
    let rest = args.get(1..).unwrap_or_default();
    if matches!(subcommand, "help" | "-h" | "--help")
        || rest
            .iter()
            .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        println!("{}", usage::reminder_usage());
        return Ok(());
    }
    let parsed = parse_args(rest);
    let mut params = Map::new();
    match subcommand {
        "add" | "set" => {
            let (project_id, session_id) = session(&parsed)?;
            let message = parsed.rest.join(" ").trim().to_string();
            let message = if message.is_empty() {
                flag(&parsed, "message").ok_or_else(|| {
                    usage_error("add needs the message: what you want to be reminded of.")
                })?
            } else {
                message
            };
            params.insert("op".into(), json!("add"));
            params.insert("projectId".into(), json!(project_id));
            params.insert("sessionId".into(), json!(session_id));
            params.insert("message".into(), json!(message));
            for key in ["at", "in"] {
                if let Some(value) = flag(&parsed, key) {
                    params.insert(key.into(), json!(value));
                }
            }
        }
        "list" | "ls" => {
            let (project_id, session_id) = session(&parsed)?;
            params.insert("op".into(), json!("list"));
            params.insert("projectId".into(), json!(project_id));
            params.insert("sessionId".into(), json!(session_id));
            params.insert("all".into(), json!(parsed.flags.truthy("all")));
        }
        "cancel" | "drop" | "delete" => {
            let reminder = parsed
                .rest
                .first()
                .cloned()
                .ok_or_else(|| usage_error("cancel needs the reminder's tag, like R3."))?;
            params.insert("op".into(), json!("cancel"));
            params.insert("reminder".into(), json!(reminder));
        }
        other => {
            return Err(CliError::Other(format!(
                "Unknown reminder command: {other}\n\n{}",
                usage::reminder_usage()
            )))
        }
    }
    let answer = call_gxserver_rpc(REMINDERS_ENDPOINT, &Value::Object(params), &parsed.flags)?;
    if parsed.flags.truthy("json") {
        print_json(&answer);
        return Ok(());
    }
    match subcommand {
        "add" | "set" => {
            let reminder = &answer["reminder"];
            println!(
                "{} set for {}. The message will arrive in this session's chat then.",
                text(reminder, "tag"),
                local_time(text(reminder, "dueAt"))
            );
        }
        "cancel" | "drop" | "delete" => {
            println!("{} cancelled.", text(&answer["reminder"], "tag"));
        }
        _ => {
            let reminders = answer["reminders"].as_array().cloned().unwrap_or_default();
            if reminders.is_empty() {
                println!("No reminders waiting in this session.");
            }
            for reminder in &reminders {
                let status = text(reminder, "status");
                let state = if status == "pending" {
                    String::new()
                } else {
                    format!(" [{status}]")
                };
                println!(
                    "{} {}{state}  {}",
                    text(reminder, "tag"),
                    local_time(text(reminder, "dueAt")),
                    text(reminder, "message").lines().next().unwrap_or_default()
                );
            }
        }
    }
    Ok(())
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn local_time(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| iso.to_string())
}

fn flag(parsed: &ParsedArgs, key: &str) -> Option<String> {
    parsed
        .flags
        .string_value(key)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn usage_error(message: &str) -> CliError {
    CliError::Other(format!("{message}\n\n{}", usage::reminder_usage()))
}

/// The session the reminder is for: `--session`, else the session this command runs in.
fn session(parsed: &ParsedArgs) -> CliResult<(String, String)> {
    if let Some(selector_text) = flag(parsed, "sessionId").or_else(|| flag(parsed, "session")) {
        let session = selector::resolve_cli_session_selector(&selector_text, &parsed.flags)?;
        let text = |key: &str| session.get(key).and_then(Value::as_str).map(str::to_string);
        return match (text("projectId"), text("sessionId")) {
            (Some(project_id), Some(session_id)) => Ok((project_id, session_id)),
            _ => Err(CliError::Other(format!(
                "Session \"{selector_text}\" does not report a project id."
            ))),
        };
    }
    notify::session_reference_from_environment().ok_or_else(|| {
        CliError::Other(
            "reminder must run inside a Ghostex session (the reminder arrives in its chat), or name one with --session."
                .to_string(),
        )
    })
}
