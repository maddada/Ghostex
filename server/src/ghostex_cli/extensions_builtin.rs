//! `ghostex extensions builtin`: read or flip the built-in extension switches a computer's gxserver
//! obeys itself (CLIProxyAPI, GBots: `built_in_extensions::COMPUTER_SWITCHES`), here, over SSH,
//! or on a connected computer with `--computer`, through `/api/machineExtensions`.
//!
//! CDXC:Extensions 2026-12-03 SEE-ALSO: server/src/machine_extensions.rs (the user decision, and who
//! may flip a switch), connected_computers/relay.rs `relayed_user_header` (the `--computer` path).

use ghostex_settings_catalog::built_in_extensions;
use serde_json::{json, Value};

use super::{
    args::Flags,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};
use crate::machine_extensions::{cli_name, MACHINE_EXTENSIONS_ENDPOINT};

pub(super) const HELP: &str =
    "Usage: ghostex extensions builtin [list] [--computer <name> | --server <profile>] [--json]
       ghostex extensions builtin <id> [on|off] [--computer <name> | --server <profile>] [--json]

The built-in extensions a computer's Ghostex turns on or off by itself, the same switches as
Settings > Extensions > Built-in:
  cliproxyapi   CLIProxyAPI (hubs you run yourself; ghostex accounts hub --help)
  gbots         GBots
<id> alone says whether it is on. Each computer has its own switches.

on and off are for you: run them from a terminal outside Ghostex on that computer, over SSH
  ssh me@server ghostex extensions builtin cliproxyapi on
or from a computer connected to it (Settings > Devices, Agent access on) with --computer <name>;
a link made with ghostex computers add can't switch them.
Agent sessions and Ghostex terminal panes can read the switches but not change them: tell the
user the command instead. Other built-in extensions are switched in Settings > Extensions
(ghostex settings open --tab extensions).";

#[derive(Debug, Default, PartialEq)]
struct Options {
    json: bool,
    positional: Vec<String>,
    computer: Option<String>,
    server: Option<String>,
}

#[derive(Debug, PartialEq)]
enum Command {
    List,
    Show(&'static str),
    Set(&'static str, bool),
}

fn parse(args: &[String]) -> CliResult<Options> {
    let mut options = Options::default();
    let mut rest = args.iter();
    let value = |flag: &str, rest: &mut std::slice::Iter<'_, String>| {
        rest.next()
            .filter(|value| !value.starts_with("--") && !value.trim().is_empty())
            .cloned()
            .ok_or_else(|| CliError::Other(format!("{flag} requires a value.")))
    };
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => options.json = true,
            "--computer" => options.computer = Some(value(arg, &mut rest)?),
            "--server" => options.server = Some(value(arg, &mut rest)?),
            other if other.starts_with("--") => {
                let (name, inline) = other.split_once('=').unwrap_or((other, ""));
                match name {
                    "--computer" if !inline.trim().is_empty() => {
                        options.computer = Some(inline.to_string())
                    }
                    "--server" if !inline.trim().is_empty() => {
                        options.server = Some(inline.to_string())
                    }
                    _ => {
                        return Err(CliError::Other(format!(
                            "Unknown argument: {name}. See ghostex extensions builtin --help."
                        )))
                    }
                }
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

/// The switch `wanted` names: its id or its title, in any case, with or without separators.
fn switch_id(wanted: &str) -> CliResult<&'static str> {
    let plain = |text: &str| {
        text.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let wanted_plain = plain(wanted);
    built_in_extensions::COMPUTER_SWITCHES
        .iter()
        .copied()
        .find(|id| plain(id) == wanted_plain || plain(built_in_extensions::title(id)) == wanted_plain)
        .ok_or_else(|| {
            let known: Vec<String> = built_in_extensions::COMPUTER_SWITCHES
                .iter()
                .map(|id| cli_name(id))
                .collect();
            CliError::Other(format!(
                "{wanted} isn't one of these switches: {}. Other built-in extensions are switched in Settings > Extensions (ghostex settings open --tab extensions).",
                known.join(", ")
            ))
        })
}

fn command(positional: &[String]) -> CliResult<Command> {
    match positional {
        [] => Ok(Command::List),
        [list] if list.eq_ignore_ascii_case("list") => Ok(Command::List),
        [id] => Ok(Command::Show(switch_id(id)?)),
        [id, state] => {
            let id = switch_id(id)?;
            match state.to_ascii_lowercase().as_str() {
                "on" => Ok(Command::Set(id, true)),
                "off" => Ok(Command::Set(id, false)),
                _ => Err(CliError::Other(format!(
                    "Say on or off, not {state}. See ghostex extensions builtin --help."
                ))),
            }
        }
        _ => Err(CliError::Other(
            "Too many arguments. See ghostex extensions builtin --help.".into(),
        )),
    }
}

fn flags(options: &Options) -> Flags {
    let mut flags = Flags::default();
    if let Some(computer) = &options.computer {
        flags.insert_text("computer", computer);
    }
    if let Some(server) = &options.server {
        flags.insert_text("server", server);
    }
    // A switch is saved through the app (or gxserver, without one) and confirmed from the file:
    // up to 18 seconds on the other side (machine_extensions.rs).
    flags.insert_text("timeout", "45000");
    flags
}

/// The other computer's Ghostex answers no `/api/machineExtensions` from a connected computer
/// until it has this verb: say so instead of only "can't use".
fn explain_older_computer(error: CliError, options: &Options) -> CliError {
    let older = |message: &str| {
        options.computer.is_some()
            && message.contains(MACHINE_EXTENSIONS_ENDPOINT)
            && message.contains("can't use")
    };
    match error {
        CliError::Rpc { message, response } if older(&message) => CliError::Rpc {
            message: format!(
                "{message}\nGhostex on that computer, or on this one, is older than this command: update it, or run the command there over SSH."
            ),
            response,
        },
        other => other,
    }
}

fn state_line(switch: &Value, computer: &str) -> String {
    format!(
        "On {computer}, {} is {}.",
        switch["title"].as_str().unwrap_or_default(),
        if switch["on"] == true { "on" } else { "off" }
    )
}

fn find<'a>(status: &'a Value, id: &str, computer: &str) -> CliResult<&'a Value> {
    status["switches"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|switch| switch["id"] == id)
        .ok_or_else(|| {
            CliError::Other(format!(
                "{} isn't available on {computer}.",
                built_in_extensions::title(id)
            ))
        })
}

/// `ghostex extensions builtin …`.
pub(super) fn run(args: &[String]) -> CliResult<()> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help" | "help"))
    {
        println!("{HELP}");
        return Ok(());
    }
    let options = parse(args)?;
    let command = command(&options.positional)?;
    let flags = flags(&options);
    let params = match &command {
        Command::Set(id, on) => json!({ "action": "set", "id": id, "on": on }),
        _ => json!({ "action": "status" }),
    };
    let status = call_gxserver_rpc(MACHINE_EXTENSIONS_ENDPOINT, &params, &flags)
        .map_err(|error| explain_older_computer(error, &options))?;
    let computer = status["computer"]
        .as_str()
        .unwrap_or("this computer")
        .to_string();
    if options.json {
        print_json(&status);
        return Ok(());
    }
    match command {
        Command::List => {
            println!("{computer}");
            for switch in status["switches"].as_array().into_iter().flatten() {
                println!(
                    "  {:<12} {:<12} {}",
                    cli_name(switch["id"].as_str().unwrap_or_default()),
                    switch["title"].as_str().unwrap_or_default(),
                    if switch["on"] == true { "on" } else { "off" }
                );
            }
        }
        Command::Show(id) => println!("{}", state_line(find(&status, id, &computer)?, &computer)),
        Command::Set(id, _) => {
            println!("{}", state_line(find(&status, id, &computer)?, &computer))
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    fn parsed(list: &[&str]) -> CliResult<(Options, Command)> {
        let options = parse(&args(list))?;
        let command = command(&options.positional)?;
        Ok((options, command))
    }

    #[test]
    fn on_and_off_name_the_switch_by_id_or_title() {
        for name in ["cliproxyapi", "CLIProxyAPI", "cliProxyApi", "cli-proxy-api"] {
            assert_eq!(
                parsed(&[name, "on"]).unwrap().1,
                Command::Set(built_in_extensions::CLI_PROXY_API, true),
                "{name}"
            );
        }
        assert_eq!(
            parsed(&["cliproxyapi", "OFF"]).unwrap().1,
            Command::Set(built_in_extensions::CLI_PROXY_API, false)
        );
        assert_eq!(
            parsed(&["gbots", "on"]).unwrap().1,
            Command::Set(built_in_extensions::GBOTS, true)
        );
    }

    #[test]
    fn no_state_reads_the_switches() {
        assert_eq!(parsed(&[]).unwrap().1, Command::List);
        assert_eq!(parsed(&["list", "--json"]).unwrap().1, Command::List);
        assert_eq!(
            parsed(&["cliproxyapi"]).unwrap().1,
            Command::Show(built_in_extensions::CLI_PROXY_API)
        );
    }

    #[test]
    fn computer_and_server_are_taken_but_not_together() {
        let (options, command) =
            parsed(&["cliproxyapi", "on", "--computer", "Warchief", "--json"]).unwrap();
        assert_eq!(
            command,
            Command::Set(built_in_extensions::CLI_PROXY_API, true)
        );
        assert_eq!(options.computer.as_deref(), Some("Warchief"));
        assert!(options.json);
        let flags = flags(&options);
        assert_eq!(flags.text("computer").as_deref(), Some("Warchief"));
        assert!(flags.text("server").is_none());

        let (options, _) = parsed(&["--server=ssh://me@ogre", "cliproxyapi", "off"]).unwrap();
        assert_eq!(options.server.as_deref(), Some("ssh://me@ogre"));

        assert!(parse(&args(&["--computer", "a", "--server", "local"])).is_err());
        assert!(parse(&args(&["cliproxyapi", "on", "--computer"])).is_err());
    }

    #[test]
    fn unknown_switches_states_and_flags_are_refused() {
        for list in [
            &["cursor", "on"][..],
            &["cliproxyapi", "enable"][..],
            &["cliproxyapi", "on", "now"][..],
            &["cliproxyapi", "on", "--force"][..],
        ] {
            assert!(parsed(list).is_err(), "{list:?}");
        }
        let Err(CliError::Other(message)) = parsed(&["cursor", "on"]) else {
            panic!("an unknown switch is refused");
        };
        assert!(message.contains("cliproxyapi") && message.contains("Settings > Extensions"));
    }

    #[test]
    fn the_answer_says_which_computer() {
        let status = json!({
            "computer": "ogre",
            "switches": [{ "id": "cliProxyApi", "title": "CLIProxyAPI", "on": true }],
        });
        let switch = find(&status, built_in_extensions::CLI_PROXY_API, "ogre").unwrap();
        assert_eq!(state_line(switch, "ogre"), "On ogre, CLIProxyAPI is on.");
        assert!(find(&status, built_in_extensions::GBOTS, "ogre").is_err());
    }

    #[test]
    fn an_older_computer_is_named_as_the_reason() {
        let options = Options {
            computer: Some("ogre".into()),
            ..Options::default()
        };
        let refused = CliError::Rpc {
            message: "Agents on another computer can't use /api/machineExtensions on ogre.".into(),
            response: json!({}),
        };
        let CliError::Rpc { message, .. } = explain_older_computer(refused, &options) else {
            panic!("stays an RPC error");
        };
        assert!(message.contains("older than this command"), "{message}");
    }
}
