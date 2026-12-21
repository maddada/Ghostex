//! `ghostex computers check` uses exactly the report the owner's app displays.
use super::{
    args::Flags,
    rpc::{request_gxserver_rpc, resolve_local_gxserver_target, CliError, CliResult},
};
use serde_json::{json, Value};

fn label(row: &Value, key: &str) -> String {
    row[key]
        .as_str()
        .unwrap_or("Unknown")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

pub(super) fn run(args: &[String]) -> CliResult<()> {
    if args.iter().any(|arg| arg != "--json") {
        return Err(CliError::Other(
            "Usage: ghostex computers check [--json]".into(),
        ));
    }
    let target = resolve_local_gxserver_target()?;
    let report = request_gxserver_rpc(
        &target,
        "/api/deviceChecks",
        &json!({"check":true}),
        &Flags::default(),
    )?;
    if args.iter().any(|a| a == "--json") {
        super::output::print_json(&report);
        return Ok(());
    }
    println!(
        "From {} · {}",
        label(&report, "origin"),
        label(&report, "checkedAt")
    );
    for device in report["devices"].as_array().into_iter().flatten() {
        let field = |key| label(device, key);
        println!(
            "\n{}  {} · {} ({})",
            field("state").to_uppercase(),
            field("name"),
            field("platform"),
            field("id")
        );
        println!("  {} · Last seen {}", field("route"), field("lastSeen"));
        if device["kind"] == "computer" {
            let result = if device["routeResult"].is_string() {
                field("routeResult")
            } else if device["sessionList"] == true {
                "Reached".into()
            } else {
                "Untested".into()
            };
            let proof = |v: &Value| {
                if v == true {
                    "verified"
                } else if v == false {
                    "failed"
                } else {
                    "untested"
                }
            };
            println!("  Saved route {result} · List {} · Test message {} · Read back {} · Real agent untested",
               proof(&device["sessionList"]),proof(&device["probe"]["message"]),proof(&device["probe"]["read"]));
        }
        let address = if device["address"].is_string() {
            format!(" {}", field("address"))
        } else {
            String::new()
        };
        println!(
            "  Tailscale {}{} · Easy Connect {} · SSH {} · Agents {}",
            field("tailscale"),
            address,
            field("easyConnect"),
            field("ssh"),
            field("agents")
        );
        for key in ["detail", "fix"] {
            if device[key].is_string() {
                println!("  {}", field(key));
            }
        }
    }
    for warning in report["warnings"].as_array().into_iter().flatten() {
        if let Some(message) = warning.as_str() {
            println!("Warning: {message}");
        }
    }
    println!("\nChannel live verifies a session-list read and a diagnostic message exchange. No model or user chat is started.");
    Ok(())
}
