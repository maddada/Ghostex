//! `ghostex role`: stable role addresses for coordinators, Ghostex AI, and GBots (GitHub #1604).

use serde_json::{json, Value};

use super::{
    agents,
    args::{parse_args, Flags},
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
    selector,
};
use crate::coordinators::ROLE_ADDRESSES_ENDPOINT;

const HELP: &str = "Manage stable role addresses for coordinators, Ghostex AI, and GBots.

USAGE
  ghostex role list [--scope project|team|chief|gbot] [--scope-id <id>] [--role-kind coordinator|chief|gbot] [--computer <name>] [--json]
  ghostex role resolve <role-address> [--project-id <id>] [--computer <name>] [--json]
  ghostex role register <slug> --target <session-ref> [--scope project|team|chief|gbot] [--scope-id <id>] [--name \"<label>\"] [--role-kind coordinator|chief|gbot] [--max-compactions <n>] [--computer <name>] [--json]
  ghostex role point <role-address> <target-ref> [--handoff <handoff-id>] [--computer <name>] [--json]
  ghostex role policy <role-address> [--max-compactions <n>] [--quiet-handoff true|false] [--computer <name>] [--json]
  ghostex role remove <role-address> [--computer <name>] [--json]

Examples:
  ghostex role register build-lead --target Sabc:P123:G456 --name \"Build Lead\" --max-compactions 3
  ghostex role resolve role:build-lead
  ghostex agents send role:build-lead \"Hold the merge until checks pass.\"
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
    let parsed = parse_args(&args[1..]);
    let flags = server_flags(&parsed.flags);
    let json_out = parsed.flags.truthy("json");

    match args[0].as_str() {
        "list" => {
            let mut params = json!({ "op": "list" });
            if let Some(s) = parsed.flags.text("scope") {
                params["scope"] = json!(s);
            }
            if let Some(sid) = parsed.flags.text("scopeId") {
                params["scopeId"] = json!(sid);
            }
            if let Some(kind) = parsed.flags.text("roleKind") {
                params["roleKind"] = json!(kind);
            }
            let res = call_gxserver_rpc(ROLE_ADDRESSES_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let roles = res["roles"].as_array().cloned().unwrap_or_default();
            if roles.is_empty() {
                println!("No role addresses registered.");
            } else {
                for r in roles {
                    let addr = agents::text(&r, "address");
                    let name = agents::text(&r, "displayName");
                    let target = agents::text(&r, "targetGlobalRef");
                    let ready = r["targetReady"].as_bool().unwrap_or(false);
                    println!(
                        "{addr}  {name} -> {target}{}",
                        if ready { "" } else { " (not ready)" }
                    );
                }
            }
            Ok(())
        }
        "resolve" => {
            let Some(address) = parsed
                .rest
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex role resolve <role-address> [--project-id <id>] [--json]"
                        .into(),
                ));
            };
            let mut params = json!({ "op": "resolve", "address": address });
            if let Some(pid) = parsed.flags.text("projectId") {
                params["projectId"] = json!(pid);
            }
            let res = call_gxserver_rpc(ROLE_ADDRESSES_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let addr = agents::text(&res, "address");
            let target = agents::text(&res, "targetGlobalRef");
            let ready = res["targetReady"].as_bool().unwrap_or(false);
            println!("{addr} -> {target} (ready={ready})");
            if let Some(from) = res.get("redirectedFrom").and_then(Value::as_str) {
                println!("  redirected from {from}");
            }
            Ok(())
        }
        "register" => {
            let Some(slug) = parsed
                .rest
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex role register <slug> --target <session-ref> [--scope project|team|chief|gbot] [--name \"<label>\"] [--max-compactions <n>] [--json]"
                        .into(),
                ));
            };
            let target_ref = parsed
                .flags
                .text("target")
                .or_else(|| parsed.rest.get(1).cloned())
                .ok_or_else(|| {
                    CliError::Other("Pass --target <session-ref> for the role.".into())
                })?;
            let target_flags = agents::inventory_flags(&flags, &target_ref)?;
            let session = selector::resolve_live_or_closed_session(&target_ref, &target_flags)?;
            let mut params = json!({
                "op": "register",
                "slug": slug,
                "displayName": parsed.flags.text("name").unwrap_or_else(|| slug.to_string()),
                "targetGlobalRef": session["globalRef"],
                "targetProjectId": session["projectId"],
                "targetSessionId": session["sessionId"],
            });
            if let Some(s) = parsed.flags.text("scope") {
                params["scope"] = json!(s);
            }
            if let Some(sid) = parsed.flags.text("scopeId") {
                params["scopeId"] = json!(sid);
            }
            if let Some(kind) = parsed.flags.text("roleKind") {
                params["roleKind"] = json!(kind);
            }
            if let Some(mc) = parsed
                .flags
                .text("maxCompactions")
                .and_then(|s| s.parse::<u64>().ok())
            {
                params["maxCompactions"] = json!(mc);
            }
            let res = call_gxserver_rpc(ROLE_ADDRESSES_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let role = &res["role"];
            println!(
                "Registered {} -> {}",
                agents::text(role, "address"),
                agents::text(role, "targetGlobalRef")
            );
            Ok(())
        }
        "point" => {
            if parsed.rest.len() < 2 {
                return Err(CliError::Other(
                    "Usage: ghostex role point <role-address> <target-ref> [--handoff <handoff-id>] [--json]"
                        .into(),
                ));
            }
            let addr = &parsed.rest[0];
            let target_ref = &parsed.rest[1];
            let target_flags = agents::inventory_flags(&flags, target_ref)?;
            let session = selector::resolve_live_or_closed_session(target_ref, &target_flags)?;
            let mut params = json!({
                "op": "point",
                "address": addr,
                "targetGlobalRef": session["globalRef"],
                "targetProjectId": session["projectId"],
                "targetSessionId": session["sessionId"],
            });
            if let Some(hid) = parsed.flags.text("handoff") {
                params["handoffId"] = json!(hid);
            }
            let res = call_gxserver_rpc(ROLE_ADDRESSES_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let role = &res["role"];
            println!(
                "Updated {} -> {} (v{})",
                agents::text(role, "address"),
                agents::text(role, "targetGlobalRef"),
                role["version"].as_i64().unwrap_or(1)
            );
            Ok(())
        }
        "policy" => {
            let Some(addr) = parsed
                .rest
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex role policy <role-address> [--max-compactions <n>] [--quiet-handoff true|false] [--json]"
                        .into(),
                ));
            };
            let mut params = json!({ "op": "policy", "address": addr });
            if let Some(mc) = parsed
                .flags
                .text("maxCompactions")
                .and_then(|s| s.parse::<u64>().ok())
            {
                params["maxCompactions"] = json!(mc);
            }
            if let Some(qh) = parsed.flags.text("quietHandoff") {
                params["quietHandoff"] = json!(qh.eq_ignore_ascii_case("true") || qh == "1");
            }
            let res = call_gxserver_rpc(ROLE_ADDRESSES_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let role = &res["role"];
            println!(
                "Updated policy on {}: {}",
                agents::text(role, "address"),
                role["policy"]
            );
            Ok(())
        }
        "remove" => {
            let Some(addr) = parsed
                .rest
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex role remove <role-address> [--json]".into(),
                ));
            };
            let res = call_gxserver_rpc(
                ROLE_ADDRESSES_ENDPOINT,
                &json!({ "op": "remove", "address": addr }),
                &flags,
            )?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!("Removed {}", agents::text(&res, "address"));
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown role command `{other}`. Run `ghostex role --help`."
        ))),
    }
}

fn server_flags(flags: &Flags) -> Flags {
    let mut out = Flags::default();
    for key in ["server", "computer"] {
        if let Some(v) = flags.string_value(key) {
            out.insert_text(key, v);
        }
    }
    out
}
