//! `ghostex connectors`: a workspace's connectors (crate::connectors): its Composio sign-in, the
//! apps connected there and the tools its agents get. A workspace is named by id or name; without
//! `--workspace` it is the default one (Personal).

use std::process::Stdio;

use serde_json::{json, Map, Value};

use super::args::{parse_args, Flags};
use super::output::print_json;
use super::rpc::{self, CliError, CliResult};
use super::web::browser_open_command;

/// Whether Connectors is on for this machine (crate::connectors::connectors_enabled_in), read from
/// its settings file like the built-in extension switches.
pub(super) fn connectors_enabled() -> bool {
    let settings = super::settings::read_settings_file().unwrap_or_default();
    crate::connectors::connectors_enabled_in(Some(&Value::Object(settings)))
}

fn connectors_off_message() -> String {
    let settings = super::settings::read_settings_file().unwrap_or_default();
    crate::connectors::connectors_off_message_in(Some(&Value::Object(settings)))
}

/// `Ok` while Connectors is on; otherwise how to turn it on.
pub fn require_connectors() -> CliResult<()> {
    if connectors_enabled() {
        return Ok(());
    }
    Err(CliError::Other(connectors_off_message()))
}

/// `ghostex connectors how <service> | setup <service> | check [<service>] | open [<section>] |
/// guide | [status] | list | add <service|url> [--name <name>] [--no-open] |
/// reconnect <name> | remove <name> | sign-in [--no-open] | sign-out | refresh | connect <app>
/// [--no-open] | disconnect <app> | tools | call <tool> [--args <json>] | rules | rule <tool|all> <ask|allow|never|default>
/// | executor …`, each with `[--workspace name|id]`, and the hidden `mcp` and `relay` that agent
/// sessions start.
pub fn connectors_command(args: &[String]) -> CliResult<()> {
    // Before the usual flags are read: its words are an agent's, and may name anything.
    if let Some(("relay", words)) = args
        .split_first()
        .map(|(first, words)| (first.as_str(), words))
    {
        return crate::connectors::run_connector_relay(words).map_err(CliError::Other);
    }
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let subcommand = parsed.rest.first().map(String::as_str).unwrap_or("status");
    if subcommand == "help" || flags.contains("help") || flags.contains("h") {
        print_help();
        return Ok(());
    }
    let rest = parsed.rest.get(1..).unwrap_or_default();
    let mut params = Map::new();
    if let Some(workspace) = flags.string_value("workspace") {
        params.insert("workspaceId".to_string(), json!(workspace));
    }
    let open = !flags.contains("no-open");
    match subcommand {
        "status" => {
            // Asks Composio which apps are connected first, so one disconnected on its dashboard
            // reads as disconnected without a refresh.
            params.insert("recheckApps".to_string(), json!("wait"));
            call_and_print("/api/readConnectors", params, &slow(flags))
        }
        "sign-in" | "signin" | "login" => {
            let result = rpc::call_gxserver_rpc("/api/signInComposio", &Value::Object(params.clone()), flags)?;
            match result.get("signInUrl").and_then(Value::as_str) {
                Some(url) => {
                    let tag = super::connectors_setup::hand_to_user(
                        super::connectors_setup::UserStep {
                            title: "Sign in to Composio for your agents".to_string(),
                            url,
                            code: None,
                            this_computer_only: true,
                        },
                        flags,
                        open,
                        &open_in_browser,
                    )?;
                    let mut params = params;
                    params.insert("workspaceId".to_string(), result.get("workspaceId").cloned().unwrap_or(Value::Null));
                    super::connectors_setup::follow(flags, tag.as_deref(), "ghostex connectors check", &|| {
                        let all = rpc::call_gxserver_rpc("/api/readConnectors", &Value::Object(params.clone()), flags)?;
                        Ok((all.pointer("/workspaces/0/composio/signedIn") == Some(&Value::Bool(true)))
                            .then(|| "Composio is signed in. Connect apps with: ghostex connectors setup <app>".to_string()))
                    })?;
                }
                None => println!("Already signed in to Composio."),
            }
            Ok(())
        }
        "sign-out" | "signout" | "logout" => call_and_print("/api/signOutComposio", params, flags),
        "refresh" => call_and_print("/api/refreshComposio", params, &slow(flags)),
        "connect" => {
            let app = rest.join(" ");
            let app = app.trim();
            if app.is_empty() {
                return Err(CliError::Other(
                    "Name the app: ghostex connectors connect <app>, like gmail or slack.".to_string(),
                ));
            }
            params.insert("app".to_string(), json!(app));
            let result =
                rpc::call_gxserver_rpc("/api/connectComposioApp", &Value::Object(params.clone()), &slow(flags))?;
            super::connectors_setup::composio_connect_step(
                &result,
                app,
                params,
                flags,
                open,
                &open_in_browser,
                &format!("ghostex connectors check {app}"),
            )
        }
        "disconnect" => {
            let app = rest.join(" ");
            let app = app.trim();
            if app.is_empty() {
                return Err(CliError::Other(
                    "Name the app: ghostex connectors disconnect <app>, like gmail or linear.".to_string(),
                ));
            }
            params.insert("app".to_string(), json!(app));
            let result = rpc::call_gxserver_rpc(
                "/api/disconnectComposioApp",
                &Value::Object(params),
                &slow(flags),
            )?;
            let name = result.get("name").and_then(Value::as_str).unwrap_or(app);
            if result.get("wasConnected").and_then(Value::as_bool) == Some(false) {
                println!("{name} wasn't connected.");
            } else {
                println!("Disconnected {name}. The workspace's other apps stay connected.");
            }
            Ok(())
        }
        "tools" => {
            if flags.contains("full") {
                params.insert("full".to_string(), json!(true));
            }
            call_and_print("/api/listComposioTools", params, &slow(flags))
        }
        "call" => {
            let Some(tool) = rest.first().map(|tool| tool.trim().to_uppercase()) else {
                return Err(CliError::Other(
                    "Name the tool: ghostex connectors call <tool> [--args '<json>'], like GMAIL_FETCH_EMAILS.".to_string(),
                ));
            };
            let arguments = match flags.string_value("args") {
                Some(text) => serde_json::from_str::<Value>(text).map_err(|error| {
                    CliError::Other(format!("--args is not valid JSON: {error}"))
                })?,
                None => json!({}),
            };
            // An app tool (GMAIL_FETCH_EMAILS) runs through Composio's own runner tool.
            let (tool, arguments) = if tool.starts_with("COMPOSIO_") {
                (tool, arguments)
            } else {
                (
                    "COMPOSIO_MULTI_EXECUTE_TOOL".to_string(),
                    json!({
                        "tools": [{ "tool_slug": tool, "arguments": arguments }],
                        "sync_response_to_workbench": false,
                    }),
                )
            };
            params.insert("tool".to_string(), json!(tool));
            params.insert("arguments".to_string(), arguments);
            let result =
                rpc::call_gxserver_rpc("/api/callComposioTool", &Value::Object(params), &slow(flags))?;
            println!(
                "{}",
                result.get("output").and_then(Value::as_str).unwrap_or_default()
            );
            Ok(())
        }
        "rules" => call_and_print("/api/readConnectorRules", params, flags),
        "rule" => {
            let (Some(tool), Some(rule)) = (rest.first(), rest.get(1)) else {
                return Err(CliError::Other(
                    "Use: ghostex connectors rule <tool|all> <ask|allow|never|default>, like `rule GMAIL_SEND_EMAIL allow` or `rule all never`.".to_string(),
                ));
            };
            params.insert("tool".to_string(), json!(tool));
            params.insert("rule".to_string(), json!(rule));
            call_and_print("/api/setConnectorRule", params, flags)
        }
        "map" => call_and_print("/api/readConnectorsMap", params, &slow(flags)),
        "how" => super::connectors_setup::how(rest, params, flags),
        "setup" => super::connectors_setup::setup(rest, params, flags, open, &open_in_browser),
        "check" => super::connectors_setup::check(rest, params, flags),
        "open" => super::connectors_setup::open(rest, flags),
        "guide" => super::connectors_setup::guide(),
        // The Claude logins helper's Check (crate::connectors claude_logins/): which claude.ai
        // connectors and MCP servers a saved Claude login has, and whether `--service` landed.
        "check-login" => {
            let Some(account) = rest.first() else {
                return Err(CliError::Other(
                    "Name the Claude login: ghostex connectors check-login <account id> [--service <name>] (ghostex connectors map lists the logins).".to_string(),
                ));
            };
            let mut params = Map::new();
            params.insert("accountId".to_string(), json!(account));
            if let Some(service) = flags.string_value("service") {
                params.insert("service".to_string(), json!(service));
            }
            call_and_print("/api/checkClaudeLoginConnectors", params, &slow(flags))
        }
        // Session details > Connectors' Reload connectors (crate::connectors reload/).
        "reload" => {
            let Some(selector) = rest.first() else {
                return Err(CliError::Other(
                    "Name the chat: ghostex connectors reload <session>.".to_string(),
                ));
            };
            let session = super::selector::resolve_cli_session_selector(selector, flags)?;
            let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
            let params = Map::from_iter([
                ("projectId".to_string(), json!(text("projectId"))),
                ("sessionId".to_string(), json!(text("sessionId"))),
            ]);
            let result =
                rpc::call_gxserver_rpc("/api/reloadSessionConnectors", &Value::Object(params), flags)?;
            match result.get("reload").and_then(Value::as_str) {
                Some("notRunning") => println!("That chat isn't running; it loads its connectors when it starts again."),
                _ => println!("Reloading: the agent restarts on its own conversation now if it is idle, else right after its current reply."),
            }
            Ok(())
        }
        // The main computer for connectors (crate::connectors main_computer/).
        "main" => match rest.first() {
            Some(pick) => call_and_print(
                "/api/setConnectorsMainComputer",
                Map::from_iter([("pick".to_string(), json!(pick))]),
                flags,
            ),
            None => {
                let result =
                    rpc::call_gxserver_rpc("/api/readConnectors", &Value::Object(params), &slow(flags))?;
                print_json(result.get("connectorsMain").unwrap_or(&Value::Null));
                Ok(())
            }
        },
        "list" | "ls" => super::connectors_servers::list(params, flags),
        "add" => super::connectors_servers::add(rest, params, flags, open, &open_in_browser),
        "reconnect" => super::connectors_servers::reconnect(rest, params, flags, open, &open_in_browser),
        "remove" | "rm" => super::connectors_servers::remove(rest, params, flags),
        "gh" | "gws" => cli_command(subcommand, rest, params, flags, open),
        "executor" => super::connectors_executor::executor_command(rest, params, flags, open_in_browser),
        "mcp" => {
            super::launchers::become_agent_tools(&["connectors".as_ref(), "mcp".as_ref()]);
            ghostex_agent_tools::connectors::run();
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown connectors command \"{other}\". Use how, setup, check, open, guide, status, list, map, check-login, reload, main, add, reconnect, remove, sign-in, sign-out, refresh, connect, disconnect, tools, call, rules, rule, gh, gws or executor."
        ))),
    }
}

/// `ghostex connectors gh|gws [status] | sign-in [--no-open] | sign-out`, and `gws client
/// <client_secret.json>|default`: the workspace's own sign-in for that tool (and the Google OAuth
/// client gws signs in with), which its Claude and Codex agents use.
fn cli_command(
    tool: &str,
    rest: &[String],
    mut params: Map<String, Value>,
    flags: &Flags,
    open: bool,
) -> CliResult<()> {
    params.insert("tool".to_string(), json!(tool));
    match rest.first().map(String::as_str).unwrap_or("status") {
        "status" => {
            let result =
                rpc::call_gxserver_rpc("/api/readConnectors", &Value::Object(params), flags)?;
            let status = result
                .pointer("/workspaces/0/cli")
                .and_then(|cli| cli.get(tool))
                .cloned()
                .unwrap_or(Value::Null);
            print_json(&status);
            Ok(())
        }
        "sign-in" | "signin" | "login" => super::connectors_setup::cli_sign_in_step(
            tool,
            params,
            flags,
            open,
            &open_in_browser,
            &format!("ghostex connectors {tool}"),
        ),
        "sign-out" | "signout" | "logout" => {
            call_and_print("/api/signOutConnectorCli", params, flags)
        }
        "client" if tool == "gws" => {
            let Some(choice) = rest.get(1).map(String::as_str) else {
                return Err(CliError::Other(
                    "Use: ghostex connectors gws client <client_secret.json> | default".to_string(),
                ));
            };
            if choice != "default" {
                let path = std::path::absolute(choice).map_err(|error| {
                    CliError::Other(format!("Couldn't read the path {choice}: {error}"))
                })?;
                params.insert("path".to_string(), json!(path.to_string_lossy()));
            }
            call_and_print("/api/setConnectorCliClient", params, flags)
        }
        other => Err(CliError::Other(format!(
            "Unknown {tool} command \"{other}\". Use status, sign-in or sign-out."
        ))),
    }
}

/// The `connectors` lines of the CLI catalog, so an agent asked to set up a connector finds
/// every verb from `ghostex connectors help`.
fn print_help() {
    println!("{}", super::usage::connectors_help_rows().join("\n"));
    println!(
        "\nFor workspace commands, --workspace name|id selects a workspace. The default is the chat’s own workspace or Personal outside a chat. Executor setup applies to every workspace on the selected computer. See ghostex connectors guide for details."
    );
}

fn open_in_browser(url: &str) -> CliResult<()> {
    browser_open_command()?
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| CliError::Other(format!("Couldn't open the browser: {error}")))
}

/// A longer RPC timeout than the CLI's 15 seconds for commands that wait on Composio or Executor:
/// a tool call may run for minutes, Executor may have to start first, and adding an app builds it.
pub(super) fn slow(flags: &Flags) -> Flags {
    let mut flags = flags.clone();
    if !flags.contains("timeout") && !flags.contains("timeoutMs") {
        flags.insert_text("timeout", "300000");
    }
    flags
}

fn call_and_print(path: &str, params: Map<String, Value>, flags: &Flags) -> CliResult<()> {
    let result = rpc::call_gxserver_rpc(path, &Value::Object(params), flags)?;
    print_json(&result);
    Ok(())
}
