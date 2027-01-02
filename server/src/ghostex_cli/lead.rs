//! `ghostex lead` (`ghostex leads`): hands-on Lead workflow over `/api/leadLinks`.
//!
//! Only unlocked when the user invokes the `*Lead` Boost or explicitly asks for `ghostex lead`
//! / "use ghostex leads command", or enabled leads for the project in its settings (enforced server-side in `agents/lead_links/consent.rs`).
//! Intentionally excluded from `ghostex agent-guide` so ordinary sessions pay zero prompt tokens.

use serde_json::{json, Value};

use crate::ghostex_cli::{
    agents,
    args::Flags,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
    usage,
};

pub(crate) const LEAD_GUIDE_MD: &str = include_str!("guide_lead.md");

pub(crate) fn run(args: &[String]) -> CliResult<()> {
    let Some(first) = args.first().map(String::as_str) else {
        println!("{}", usage::lead_usage());
        return Ok(());
    };
    if matches!(first, "-h" | "--help" | "help") {
        println!("{}", usage::lead_usage());
        return Ok(());
    }
    let rest = &args[1..];
    match first {
        "guide" => {
            crate::ghostex_cli::computers::refuse_other_computer(rest, "ghostex lead guide")?;
            print!("{LEAD_GUIDE_MD}");
            Ok(())
        }
        "start" => {
            if rest.is_empty()
                || rest
                    .iter()
                    .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
            {
                println!("{}", usage::lead_usage());
                return Ok(());
            }
            let mut forwarded = Vec::with_capacity(rest.len() + 3);
            forwarded.push("create".to_string());
            if !has_flag(rest, "--lead") {
                forwarded.push("--lead".to_string());
                forwarded.push("self".to_string());
            }
            forwarded.extend(rest.iter().cloned());
            agents::run(&forwarded)
        }
        "link" => {
            if rest.is_empty()
                || rest
                    .iter()
                    .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
            {
                println!("{}", usage::lead_usage());
                return Ok(());
            }
            let mut forwarded = Vec::with_capacity(rest.len() + 3);
            forwarded.push("link".to_string());
            if !has_flag(rest, "--lead") {
                forwarded.push("--lead".to_string());
                forwarded.push("self".to_string());
            }
            forwarded.extend(rest.iter().cloned());
            agents::run(&forwarded)
        }
        "unlink" => {
            if rest.is_empty()
                || rest
                    .iter()
                    .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
            {
                println!("{}", usage::lead_usage());
                return Ok(());
            }
            let mut forwarded = Vec::with_capacity(rest.len() + 1);
            forwarded.push("unlink".to_string());
            forwarded.extend(rest.iter().cloned());
            agents::run(&forwarded)
        }
        "stop" => {
            if rest
                .iter()
                .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
            {
                println!("{}", usage::lead_usage());
                return Ok(());
            }
            let mut forwarded = Vec::with_capacity(rest.len() + 2);
            forwarded.push("unlink".to_string());
            forwarded.push("--all".to_string());
            forwarded.extend(rest.iter().cloned());
            agents::run(&forwarded)
        }
        "role" => {
            let mut forwarded = Vec::with_capacity(rest.len() + 1);
            forwarded.push("role".to_string());
            forwarded.extend(rest.iter().cloned());
            agents::run(&forwarded)
        }
        "status" | "list" | "links" => status(rest),
        other => Err(CliError::Other(format!(
            "Unknown lead command: {other}. See ghostex lead --help."
        ))),
    }
}

fn has_flag(args: &[String], flag: &str) -> bool {
    for arg in args {
        if arg == "--" {
            break;
        }
        if arg == flag {
            return true;
        }
    }
    false
}

fn status(args: &[String]) -> CliResult<()> {
    let mut all = false;
    let mut as_json = false;
    let mut flags = Flags::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{}", usage::lead_usage());
                return Ok(());
            }
            "--all" => all = true,
            "--json" => as_json = true,
            "--server" => {
                let value = iter
                    .next()
                    .filter(|v| !v.starts_with("--") && !v.is_empty())
                    .ok_or_else(|| CliError::Other("--server requires a value.".into()))?;
                flags.insert_text("server", value);
            }
            other => {
                return Err(CliError::Other(format!(
                    "Unknown option for lead status: {other}. See ghostex lead --help."
                )));
            }
        }
    }
    let caller = (!all).then(agents::caller).and_then(Result::ok);
    let mut params = json!({ "op": "list" });
    if let Some(caller) = &caller {
        params["leadProjectId"] = caller["projectId"].clone();
        params["leadSessionId"] = caller["sessionId"].clone();
    }
    let result = call_gxserver_rpc(
        crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
        &params,
        &flags,
    )?;
    let standing_role = caller.as_ref().and_then(|caller| {
        call_gxserver_rpc(
            crate::agents::standing_role::SESSION_STANDING_ROLE_ENDPOINT,
            &json!({
                "op": "show",
                "projectId": caller["projectId"],
                "sessionId": caller["sessionId"],
            }),
            &flags,
        )
        .ok()
        .and_then(|resp| resp.get("role").and_then(Value::as_str).map(str::to_string))
        .filter(|role| !role.trim().is_empty())
    });
    let mut out = json!({
        "ok": true,
        "leadEnabled": result.get("leadEnabled").and_then(Value::as_bool).unwrap_or(false),
        "standingRole": standing_role,
        "links": result["links"],
    });
    if result["reportsTo"]
        .as_array()
        .is_some_and(|chain| !chain.is_empty())
    {
        out["reportsTo"] = result["reportsTo"].clone();
    }
    if as_json {
        print_json(&out);
        return Ok(());
    }
    if let Some(role) = out["standingRole"].as_str() {
        println!("Standing role: {role}");
    }
    if let Some(reports_to) = out.get("reportsTo").and_then(Value::as_array) {
        if let Some(direct) = reports_to.last() {
            let label = agents::text(direct, "title");
            let label = if label.is_empty() {
                agents::text(direct, "globalRef")
            } else {
                label
            };
            println!("You report to: {label}");
        }
    }
    let rows = out["links"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        if all {
            println!("No sessions are linked to a lead.");
        } else if out["leadEnabled"] == json!(true) {
            println!("Lead mode is active. No workers linked yet. Start one with `ghostex lead start <agent-id> --title \"...\" --task \"...\"`.");
        } else {
            println!("No workers linked to this session.");
        }
        return Ok(());
    }
    println!("REFERENCE\tSTATE\tTITLE\tREPORT OWED\tREPORT MARKER\tLOCATION");
    for row in rows {
        let title = agents::text(&row, "title").replace(['\n', '\r', '\t'], " ");
        let state = row
            .get("state")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("idle");
        let location = if row["remote"] == json!(true) {
            let computer = agents::text(&row, "computer");
            if computer.is_empty() {
                "remote".to_string()
            } else {
                computer.to_string()
            }
        } else {
            "local".to_string()
        };
        let role_tag = if row["isLead"] == json!(true) {
            " (sub-lead)"
        } else {
            ""
        };
        println!(
            "{}\t{}\t{}{}\t{}\t{}\t{}",
            agents::text(&row, "globalRef"),
            state,
            title,
            role_tag,
            if row["reportOwed"] == json!(true) {
                "yes"
            } else {
                "no"
            },
            row["reportMarker"].as_str().unwrap_or("-"),
            location,
        );
    }
    Ok(())
}
