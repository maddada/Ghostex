//! `ghostex accounts hub setup` and `ghostex accounts hub sign-in`: set up a CLIProxyAPI hub on this
//! or a connected computer and connect this computer to it, then sign Claude and Codex accounts into
//! it, all from a terminal (server/src/accounts/hub/setup/).
//!
//! CDXC:AgentProviders 2026-12-13 DECISION in server/src/accounts/hub/mod.rs. The keys the hub
//! computer answers go straight into this computer's hub list and are never printed, not even with
//! --json.

use std::io::{BufRead, IsTerminal, Write};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::{
    args::Flags,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};
use crate::accounts::hub::setup::ENDPOINT;
use crate::machine_extensions::MACHINE_EXTENSIONS_ENDPOINT;
use ghostex_settings_catalog::built_in_extensions::CLI_PROXY_API;

#[derive(Default)]
struct Options {
    json: bool,
    positional: Vec<String>,
    computer: Option<String>,
    server: Option<String>,
    name: Option<String>,
    listen: Option<String>,
    port: Option<u64>,
    no_connect: bool,
    no_browser: bool,
}

fn parse(args: &[String]) -> CliResult<Options> {
    let mut options = Options::default();
    let mut rest = args.iter();
    let value = |flag: &str, rest: &mut std::slice::Iter<'_, String>| {
        rest.next()
            .filter(|value| !value.starts_with("--"))
            .cloned()
            .ok_or_else(|| CliError::Other(format!("{flag} requires a value.")))
    };
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => options.json = true,
            "--computer" => options.computer = Some(value(arg, &mut rest)?),
            "--server" => options.server = Some(value(arg, &mut rest)?),
            "--name" | "--label" => options.name = Some(value(arg, &mut rest)?),
            "--listen" => options.listen = Some(value(arg, &mut rest)?),
            "--port" => {
                let port = value(arg, &mut rest)?;
                options.port =
                    Some(port.parse().map_err(|_| {
                        CliError::Other(format!("--port takes a number, not {port}."))
                    })?);
            }
            "--no-connect" => options.no_connect = true,
            "--no-browser" => options.no_browser = true,
            other if other.starts_with("--") => {
                return Err(CliError::Other(format!(
                    "Unknown argument: {other}. See ghostex accounts hub --help."
                )))
            }
            other => options.positional.push(other.to_string()),
        }
    }
    if options.computer.is_some() && options.server.is_some() {
        return Err(CliError::Other(
            "Use --computer or --server, not both.".into(),
        ));
    }
    Ok(options)
}

/// Flags for a call to this computer (or `--server`), waiting up to `timeout_ms`.
fn here(options: &Options, timeout_ms: &str) -> Flags {
    let mut flags = Flags::default();
    if let Some(server) = &options.server {
        flags.insert_text("server", server);
    }
    flags.insert_text("timeout", timeout_ms);
    flags
}

fn accounts(params: Value, flags: &Flags) -> CliResult<Value> {
    call_gxserver_rpc("/api/agentAccounts", &params, flags)
}

/// The hub computer's Ghostex answers no setup until it has this command: say so.
fn explain_older(error: CliError, computer: Option<&str>) -> CliError {
    match error {
        CliError::Rpc { message, response } if message.contains(ENDPOINT) => CliError::Rpc {
            message: format!(
                "{message}\nGhostex on {}, or on this computer, is older than this command: update it, or run the command there over SSH.",
                computer.unwrap_or("that computer")
            ),
            response,
        },
        other => other,
    }
}

/// Adds the hub at `address` to this computer's hub list, or gives the one already there its new
/// keys. Answers whether it was already listed.
fn connect_here(options: &Options, answer: &Value) -> CliResult<bool> {
    let flags = here(options, "90000");
    call_gxserver_rpc(
        MACHINE_EXTENSIONS_ENDPOINT,
        &json!({ "action": "set", "id": CLI_PROXY_API, "on": true }),
        &here(options, "45000"),
    )?;
    let address = answer["address"].as_str().unwrap_or_default();
    let listed = accounts(json!({ "operation": "list" }), &flags)?;
    let saved = listed["cliproxyHubs"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|hub| hub["url"].as_str() == Some(address))
        .and_then(|hub| hub["id"].as_str())
        .map(str::to_string);
    let mut params = Map::new();
    match &saved {
        Some(id) => {
            params.insert("operation".into(), json!("hubUpdate"));
            params.insert("hubId".into(), json!(id));
        }
        None => {
            params.insert("operation".into(), json!("hubAdd"));
            params.insert("url".into(), json!(address));
            params.insert("label".into(), answer["label"].clone());
        }
    }
    params.insert("clientKey".into(), answer["clientKey"].clone());
    params.insert("managementKey".into(), answer["managementKey"].clone());
    accounts(Value::Object(params), &flags)?;
    Ok(saved.is_some())
}

/// `ghostex accounts hub setup`.
pub(super) fn setup(args: &[String]) -> CliResult<()> {
    let options = parse(args)?;
    if !options.positional.is_empty() {
        return Err(CliError::Other(format!(
            "Unknown argument: {}. See ghostex accounts hub --help.",
            options.positional[0]
        )));
    }
    let mut flags = here(&options, "600000");
    if let Some(computer) = &options.computer {
        flags.insert_text("computer", computer);
    }
    let mut params = Map::new();
    if let Some(name) = &options.name {
        params.insert("label".into(), json!(name));
    }
    if let Some(listen) = &options.listen {
        params.insert("listen".into(), json!(listen));
    }
    if let Some(port) = options.port {
        params.insert("port".into(), json!(port));
    }
    if options.no_connect && options.computer.is_none() {
        params.insert("connectHere".into(), json!(false));
    }
    if !options.json {
        println!(
            "Setting up the hub on {}. This can take a minute…",
            options.computer.as_deref().unwrap_or("this computer")
        );
    }
    let answer = call_gxserver_rpc(ENDPOINT, &Value::Object(params), &flags)
        .map_err(|error| explain_older(error, options.computer.as_deref()))?;
    let reachable = answer["reachableFromOtherComputers"] == true;
    let mut notes: Vec<String> = answer["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|note| note.as_str().map(str::to_string))
        .collect();
    let connected_here = if options.computer.is_none() || options.no_connect {
        None
    } else if !reachable {
        notes.push(
            "This computer wasn't connected, because the hub only answers on its own computer."
                .into(),
        );
        None
    } else {
        Some(connect_here(&options, &answer)?)
    };
    let computer = answer["computer"].as_str().unwrap_or("that computer");
    if options.json {
        let mut shown = answer.clone();
        if let Some(object) = shown.as_object_mut() {
            object.remove("clientKey");
            object.remove("managementKey");
            object.insert(
                "connectedThisComputer".into(),
                json!(connected_here.is_some()),
            );
            object.insert("notes".into(), json!(notes));
        }
        print_json(&shown);
        return Ok(());
    }
    let text = |key: &str| answer[key].as_str().unwrap_or_default();
    println!(
        "{} the CLIProxyAPI hub on {computer}{}: {}",
        if answer["adopted"] == true {
            "Took over"
        } else {
            "Installed"
        },
        if text("version").is_empty() {
            String::new()
        } else {
            format!(" (version {})", text("version"))
        },
        text("address"),
    );
    if let Some(backup) = answer["backup"].as_str() {
        println!("Its old config is saved as {backup}.");
    }
    println!(
        "It has {} account{}.",
        answer["accounts"].as_u64().unwrap_or(0),
        if answer["accounts"].as_u64() == Some(1) {
            ""
        } else {
            "s"
        }
    );
    if answer["connectedHere"] == true {
        println!("{computer} is connected to it as \"{}\".", text("label"));
    }
    match connected_here {
        Some(true) => println!(
            "This computer's hub \"{}\" has its new keys.",
            text("label")
        ),
        Some(false) => println!("This computer is connected to it as \"{}\".", text("label")),
        None => {}
    }
    for note in notes {
        println!("{note}");
    }
    println!(
        "Next: sign accounts into it with ghostex accounts hub sign-in claude|codex \"{}\".",
        text("label")
    );
    Ok(())
}

fn open_in_browser(url: &str) -> bool {
    super::web::browser_open_command()
        .ok()
        .and_then(|mut command| {
            command
                .arg(url)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        })
        .is_some()
}

/// `ghostex accounts hub sign-in claude|codex [<hub>]`.
pub(super) fn sign_in(args: &[String]) -> CliResult<()> {
    let options = parse(args)?;
    if options.computer.is_some() {
        return Err(CliError::Other(
            "Sign in from the computer whose browser you use: run this there, without --computer. The account goes to the hub either way.".into(),
        ));
    }
    let (provider, wanted) = match options.positional.as_slice() {
        [provider] => (provider.to_ascii_lowercase(), None),
        [provider, hub] => (provider.to_ascii_lowercase(), Some(hub.clone())),
        _ => {
            return Err(CliError::Other(
                "hub sign-in needs claude or codex, and the hub's name when there is more than one. See ghostex accounts hub --help.".into(),
            ))
        }
    };
    if provider != "claude" && provider != "codex" {
        return Err(CliError::Other(format!(
            "hub sign-in takes claude or codex, not {provider}."
        )));
    }
    let flags = here(&options, "90000");
    let listed = accounts(json!({ "operation": "list" }), &flags)?;
    let hubs: Vec<Value> = listed["cliproxyHubs"]
        .as_array()
        .cloned()
        .ok_or_else(|| CliError::Other("CLIProxyAPI is turned off on this computer. Set up a hub with ghostex accounts hub setup, or turn it on with ghostex extensions builtin cliproxyapi on.".into()))?;
    let text = |hub: &Value, key: &str| hub[key].as_str().unwrap_or_default().to_string();
    let hub = match &wanted {
        Some(wanted) => hubs.iter().find(|hub| {
            text(hub, "id") == *wanted
                || text(hub, "label").eq_ignore_ascii_case(wanted)
                || text(hub, "host").eq_ignore_ascii_case(wanted)
        }),
        None if hubs.len() == 1 => hubs.first(),
        None => None,
    }
    .ok_or_else(|| {
        let names: Vec<String> = hubs.iter().map(|hub| text(hub, "label")).collect();
        CliError::Other(if names.is_empty() {
            "No hub is added. Set one up with ghostex accounts hub setup.".into()
        } else {
            format!("Name the hub: {}.", names.join(", "))
        })
    })?;
    let hub_id = text(hub, "id");
    let label = text(hub, "label");
    let started = accounts(
        json!({
            "operation": "hubOAuthStart",
            "hubId": hub_id,
            "provider": provider,
            "localCallback": !options.no_browser,
        }),
        &flags,
    )?;
    let url = started["url"].as_str().unwrap_or_default().to_string();
    let state = started["state"].as_str().unwrap_or_default().to_string();
    if url.is_empty() || state.is_empty() {
        return Err(CliError::Other(
            "The hub didn't give a sign-in page.".into(),
        ));
    }
    let title = if provider == "claude" {
        "Claude"
    } else {
        "Codex"
    };
    println!("Sign in to {title} for the hub \"{label}\":\n{url}");
    if options.no_browser {
        println!("Open that page in any browser and sign in. When it ends on a page that doesn't load, copy that page's whole address and paste it here, then press Enter:");
        if std::io::stdin().is_terminal() {
            print!("> ");
            let _ = std::io::stdout().flush();
        }
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|error| CliError::Other(format!("Could not read the address: {error}")))?;
        let input = line.trim();
        if input.is_empty() {
            let _ = accounts(
                json!({ "operation": "hubOAuthCancel", "hubId": hub_id, "state": state }),
                &flags,
            );
            return Err(CliError::Other(
                "Nothing was pasted, so the sign-in was cancelled.".into(),
            ));
        }
        accounts(
            json!({
                "operation": "hubOAuthCallback",
                "hubId": hub_id,
                "provider": provider,
                "state": state,
                "input": input,
            }),
            &flags,
        )?;
    } else if !open_in_browser(&url) {
        println!("Open that page in this computer's browser to sign in.");
    } else {
        println!("Opened it in your browser. Waiting for the sign-in to finish…");
    }
    let begun = Instant::now();
    loop {
        let status = accounts(
            json!({ "operation": "hubOAuthStatus", "hubId": hub_id, "state": state }),
            &flags,
        )?;
        match status["status"].as_str() {
            Some("ok") => break,
            Some("error") => {
                return Err(CliError::Other(format!(
                    "The sign-in didn't finish: {}",
                    status["error"].as_str().unwrap_or("the hub refused it.")
                )))
            }
            _ if begun.elapsed() > Duration::from_secs(10 * 60) => {
                let _ = accounts(
                    json!({ "operation": "hubOAuthCancel", "hubId": hub_id, "state": state }),
                    &flags,
                );
                return Err(CliError::Other(
                    "The sign-in took longer than 10 minutes, so it was cancelled. Run the command again.".into(),
                ));
            }
            _ => std::thread::sleep(Duration::from_secs(2)),
        }
    }
    if options.json {
        print_json(&json!({ "ok": true, "hubId": hub_id, "provider": provider }));
    } else {
        println!("Signed in. The {title} account is on the hub \"{label}\"; ghostex accounts hub list shows it.");
    }
    Ok(())
}
