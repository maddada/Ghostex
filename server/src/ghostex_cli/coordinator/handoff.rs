//! `ghostex coordinator handoff`: resumable verified handoffs with structured transfer receipts,
//! final-version successor preparation, and atomic role-address updates (GitHub #1604).

use serde_json::{json, Value};

use super::command::{resolve_thread_session, server_flags};
use crate::coordinators::{is_role_address_ref, ROLE_HANDOFF_ENDPOINT};
use crate::ghostex_cli::{
    agents,
    args::ParsedArgs,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

const HELP: &str = "Run a resumable, verified coordinator handoff with transfer receipts and stable role updates.

USAGE
  ghostex coordinator handoff preview <from-ref|role:...> [--to <to-ref>] [--include-sleeping | --skip-sleeping] [--carry-notes <1,2>] [--carry-notes-ref] [--computer <name>] [--json]
  ghostex coordinator handoff prepare <from-ref|role:...> [--to <existing-v2-ref>] [--role <role:...>] [--title \"<title>\"] [--computer <name>] [--json]
  ghostex coordinator handoff transfer <handoff-id> [--include-sleeping | --skip-sleeping] [--carry-notes <1,2>] [--carry-notes-ref] [--no-page] [--computer <name>] [--json]
  ghostex coordinator handoff ack <handoff-id> [--computer <name>] [--json]
  ghostex coordinator handoff commit <handoff-id> [--accept-unresolved] [--force-ack] [--computer <name>] [--json]
  ghostex coordinator handoff resume <handoff-id> [--computer <name>] [--json]
  ghostex coordinator handoff cancel <handoff-id> [--computer <name>] [--json]
  ghostex coordinator handoff status <handoff-id|session-ref> [--computer <name>] [--json]
  ghostex coordinator handoff list [--session <ref>] [--limit <n>] [--computer <name>] [--json]
";

pub(super) fn run(parsed: &ParsedArgs) -> CliResult<()> {
    let Some(sub) = parsed.rest.first().map(String::as_str) else {
        print!("{HELP}");
        return Ok(());
    };
    if matches!(sub, "help" | "-h" | "--help") {
        print!("{HELP}");
        return Ok(());
    }
    let mut flags = server_flags(&parsed.flags);
    if let Some(computer) = parsed.flags.string_value("computer") {
        flags.insert_text("computer", computer);
    }
    if matches!(sub, "preview" | "prepare" | "status") {
        if let Some(reference) = parsed.rest.get(1) {
            flags = agents::inventory_flags(&flags, reference)?;
        }
    }
    let json_out = parsed.flags.truthy("json");

    match sub {
        "preview" => {
            let Some(from_arg) = parsed
                .rest
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator handoff preview <from-ref|role:...> [--to <to-ref>] [--json]"
                        .into(),
                ));
            };
            let mut params = json!({ "op": "preview" });
            attach_source_ref(&mut params, from_arg, &flags)?;
            if let Some(to_ref) = parsed.flags.text("to") {
                let (dest, _) = resolve_thread_session(&to_ref, &flags)?;
                if let Some((server, _)) =
                    dest["globalRef"].as_str().and_then(|r| r.split_once(':'))
                {
                    params["toServerId"] = json!(server);
                }
                params["toProjectId"] = dest["projectId"].clone();
                params["toSessionId"] = dest["sessionId"].clone();
            }
            attach_transfer_flags(&mut params, parsed);
            let res = call_gxserver_rpc(ROLE_HANDOFF_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!(
                "Handoff preview for {} (quietNow={})",
                res.pointer("/source/globalRef")
                    .and_then(Value::as_str)
                    .unwrap_or(from_arg),
                res["quietNow"].as_bool().unwrap_or(false)
            );
            if let Some(rc) = res.pointer("/preview/receipt/counts") {
                println!(
                    "  Receipt: {} moved, {} alreadyOwned, {} skipped, {} blocked",
                    rc["moved"].as_u64().unwrap_or(0),
                    rc["alreadyOwned"].as_u64().unwrap_or(0),
                    rc["skipped"].as_u64().unwrap_or(0),
                    rc["blocked"].as_u64().unwrap_or(0)
                );
            }
            print_left_behind_lines(res.pointer("/preview/skippedPolicy/lines"));
            Ok(())
        }
        "prepare" => {
            let Some(from_arg) = parsed
                .rest
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator handoff prepare <from-ref|role:...> [--to <existing-v2-ref>] [--role <role:...>] [--json]"
                        .into(),
                ));
            };
            let mut params = json!({ "op": "prepare" });
            attach_source_ref(&mut params, from_arg, &flags)?;
            if let Some(to_ref) = parsed.flags.text("to") {
                let (dest, _) = resolve_thread_session(&to_ref, &flags)?;
                if let Some((server, _)) =
                    dest["globalRef"].as_str().and_then(|r| r.split_once(':'))
                {
                    params["toServerId"] = json!(server);
                }
                params["toProjectId"] = dest["projectId"].clone();
                params["toSessionId"] = dest["sessionId"].clone();
            }
            if let Some(role) = parsed.flags.text("role") {
                params["roleAddress"] = json!(role);
            }
            if let Some(title) = parsed.flags.text("title") {
                params["title"] = json!(title);
            }
            let res = call_gxserver_rpc(ROLE_HANDOFF_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!(
                "Prepared handoff {} -> successor {} (v2; old owner still reachable)",
                agents::text(&res, "handoffId"),
                res.pointer("/target/globalRef")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            );
            if let Some(fb) = res.get("modelFallback").filter(|v| v.is_object()) {
                let model = fb.get("droppedModel").and_then(Value::as_str);
                let effort = fb.get("droppedEffort").and_then(Value::as_str);
                match (model, effort) {
                    (Some(m), Some(e)) => println!(
                        "  Note: model and effort fell back to default ({m} / {e} could not be carried)."
                    ),
                    (Some(m), None) => println!(
                        "  Note: model fell back to default ({m} could not be carried)."
                    ),
                    (None, Some(e)) => println!(
                        "  Note: effort fell back to default ({e} could not be carried)."
                    ),
                    (None, None) => {}
                }
            }
            if let Some(notice) = res.get("approvalNotRaised").and_then(Value::as_str) {
                println!("  Note: {notice}");
            }
            Ok(())
        }
        "transfer" | "resume" => {
            let Some(hid) = parsed
                .rest
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(format!(
                    "Usage: ghostex coordinator handoff {sub} <handoff-id> [--json]"
                )));
            };
            let mut params = json!({ "op": sub, "handoffId": hid });
            attach_transfer_flags(&mut params, parsed);
            let res = call_gxserver_rpc(ROLE_HANDOFF_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let rc = &res["receipt"]["counts"];
            println!(
                "Handoff {hid} ({}): {} moved, {} alreadyOwned, {} skipped, {} blocked (unresolved={})",
                agents::text(&res, "state"),
                rc["moved"].as_u64().unwrap_or(0),
                rc["alreadyOwned"].as_u64().unwrap_or(0),
                rc["skipped"].as_u64().unwrap_or(0),
                rc["blocked"].as_u64().unwrap_or(0),
                res["unresolvedCount"].as_u64().unwrap_or(0)
            );
            print_left_behind_lines(res.pointer("/import/skippedPolicy/lines"));
            Ok(())
        }
        "ack" => {
            let Some(hid) = parsed
                .rest
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator handoff ack <handoff-id> [--json]".into(),
                ));
            };
            let res = call_gxserver_rpc(
                ROLE_HANDOFF_ENDPOINT,
                &json!({ "op": "ack", "handoffId": hid }),
                &flags,
            )?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!(
                "Acknowledged handoff {hid} (state={})",
                agents::text(&res, "state")
            );
            Ok(())
        }
        "commit" => {
            let Some(hid) = parsed
                .rest
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator handoff commit <handoff-id> [--accept-unresolved] [--json]"
                        .into(),
                ));
            };
            let res = call_gxserver_rpc(
                ROLE_HANDOFF_ENDPOINT,
                &json!({
                    "op": "commit",
                    "handoffId": hid,
                    "acceptUnresolved": parsed.flags.truthy("acceptUnresolved"),
                    "forceAck": parsed.flags.truthy("forceAck"),
                }),
                &flags,
            )?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!(
                "Committed handoff {hid}: successor {} is now active (updated roles: {:?})",
                res.pointer("/target/globalRef")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                res["updatedRoles"]
            );
            if let Some(autos) = res["movedAutomations"]
                .as_array()
                .filter(|arr| !arr.is_empty())
            {
                println!("  Automations moved to successor: {}", autos.len());
            }
            Ok(())
        }
        "cancel" | "undo" => {
            let Some(hid) = parsed
                .rest
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator handoff cancel <handoff-id> [--json]".into(),
                ));
            };
            let res = call_gxserver_rpc(
                ROLE_HANDOFF_ENDPOINT,
                &json!({ "op": "cancel", "handoffId": hid }),
                &flags,
            )?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let restored = res["restoredWorkItems"].as_u64().unwrap_or(0);
            println!(
                "Cancelled handoff {hid} (state={}, restored {restored} work item(s)).",
                agents::text(&res, "state")
            );
            if let Some(note) = res.get("note").and_then(Value::as_str) {
                println!("  Note: {note}");
            }
            Ok(())
        }
        "status" => {
            let Some(arg) = parsed
                .rest
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex coordinator handoff status <handoff-id|session-ref> [--json]"
                        .into(),
                ));
            };
            let params = if arg.starts_with("ho_") {
                json!({ "op": "status", "handoffId": arg })
            } else {
                let (session, _) = resolve_thread_session(arg, &flags)?;
                json!({
                    "op": "status",
                    "projectId": session["projectId"],
                    "sessionId": session["sessionId"],
                })
            };
            let res = call_gxserver_rpc(ROLE_HANDOFF_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&res).unwrap_or_else(|_| res.to_string())
            );
            Ok(())
        }
        "list" => {
            let mut params = json!({ "op": "list" });
            if let Some(sess_ref) = parsed.flags.text("session") {
                let (session, _) = resolve_thread_session(&sess_ref, &flags)?;
                if let Some((server, _)) = session["globalRef"]
                    .as_str()
                    .and_then(|r| r.split_once(':'))
                {
                    params["fromServerId"] = json!(server);
                }
                params["projectId"] = session["projectId"].clone();
                params["sessionId"] = session["sessionId"].clone();
            }
            if let Some(lim) = parsed
                .flags
                .text("limit")
                .and_then(|s| s.parse::<u64>().ok())
            {
                params["limit"] = json!(lim);
            }
            let res = call_gxserver_rpc(ROLE_HANDOFF_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            for h in res["handoffs"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{}  {}  {} -> {} (unresolved={})",
                    agents::text(&h, "handoffId"),
                    agents::text(&h, "state"),
                    h.pointer("/source/globalRef")
                        .and_then(Value::as_str)
                        .unwrap_or("-"),
                    h.pointer("/target/globalRef")
                        .and_then(Value::as_str)
                        .unwrap_or("-"),
                    h["unresolvedCount"].as_u64().unwrap_or(0)
                );
            }
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown handoff command `{other}`. Run `ghostex coordinator handoff --help`."
        ))),
    }
}

fn attach_source_ref(
    params: &mut Value,
    from_arg: &str,
    flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<()> {
    if is_role_address_ref(from_arg) {
        params["roleAddress"] = json!(from_arg);
        return Ok(());
    }
    let (source, _) = resolve_thread_session(from_arg, flags)?;
    if let Some((server, _)) = source["globalRef"].as_str().and_then(|r| r.split_once(':')) {
        params["fromServerId"] = json!(server);
    }
    params["fromProjectId"] = source["projectId"].clone();
    params["fromSessionId"] = source["sessionId"].clone();
    Ok(())
}

fn attach_transfer_flags(params: &mut Value, parsed: &ParsedArgs) {
    if parsed.flags.truthy("includeSleeping") {
        params["includeSleeping"] = json!(true);
    }
    if parsed.flags.truthy("skipSleeping") {
        params["skipSleeping"] = json!(true);
    }
    if parsed.flags.truthy("noPage") {
        params["noPage"] = json!(true);
    }
    if parsed.flags.truthy("carryNotesRef") {
        params["carryNotesRef"] = json!(true);
    }
    if let Some(raw) = parsed.flags.text("carryNotes") {
        let nums: Vec<u64> = raw
            .split(',')
            .filter_map(|s| s.trim().parse::<u64>().ok())
            .filter(|n| *n > 0)
            .collect();
        if !nums.is_empty() {
            params["carryNotes"] = json!(nums);
        }
    }
}

fn print_left_behind_lines(lines: Option<&Value>) {
    let Some(arr) = lines.and_then(Value::as_array).filter(|a| !a.is_empty()) else {
        return;
    };
    println!("  Left behind:");
    for line in arr {
        if let Some(text) = line.as_str() {
            println!("    - {text}");
        }
    }
}
