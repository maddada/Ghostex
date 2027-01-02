use crate::ghostex_cli::{
    args::{FlagValue, Flags},
    output::print_json,
    rpc::{
        caller_session_from_env, request_gxserver_rpc, resolve_local_gxserver_target, CliError,
        CliResult,
    },
};
use serde_json::json;
use std::io::{self, IsTerminal, Write};

pub(super) fn run(args: &[String]) -> CliResult<()> {
    if !args.iter().any(|arg| arg == "--all")
        || args
            .iter()
            .any(|arg| !matches!(arg.as_str(), "--all" | "--force" | "--json"))
    {
        return Err(CliError::Other(
            "Usage: ghostex agents stop --all [--force] [--json]".into(),
        ));
    }
    if caller_session_from_env().is_some()
        || std::env::var_os("GHOSTEX_SESSION_AGENT").is_some()
        || !io::stdin().is_terminal()
        || !io::stderr().is_terminal()
    {
        return Err(CliError::Other(
            "Run this in your own terminal outside Ghostex.".into(),
        ));
    }
    let force = args.iter().any(|arg| arg == "--force");
    eprintln!(
        "Stop all agents on this computer? Ghostex keeps your chats, drafts and queued messages."
    );
    if force {
        eprintln!("Forcing agents to quit after the interrupt can lose unsaved work.");
    }
    eprint!("Type 'quit all agents' to confirm: ");
    let mut line = String::new();
    io::stderr().flush()?;
    io::stdin().read_line(&mut line)?;
    if line.trim() != "quit all agents" {
        return Err(CliError::Other("Cancelled.".into()));
    }
    let mut flags = Flags::default();
    flags
        .0
        .insert("timeout".into(), FlagValue::Text("120000".into()));
    let target = resolve_local_gxserver_target()?;
    let result = request_gxserver_rpc(
        &target,
        "/api/stopAllAgents",
        &json!({"force":force,"terminalConfirmation":line.trim()}),
        &flags,
    )?;
    let Some(remaining) = result["stillRunning"].as_array() else {
        return Err(CliError::Other(
            "Ghostex did not report which agents stopped.".into(),
        ));
    };
    if args.iter().any(|arg| arg == "--json") {
        print_json(&result);
    } else {
        println!("Agents stopped: {}", result["stopped"]);
        for name in remaining.iter().filter_map(|name| name.as_str()) {
            println!("Still running: {name}");
        }
    }
    if !remaining.is_empty() {
        crate::ghostex_cli::set_exit_code(1);
    }
    Ok(())
}
