//! `ghostex cleanup`: safe finished-chat archiving, owner-granted Chief cleanup scopes,
//! reversible chat restore, and read-only disk cleanup preview (GitHub #1604).

use serde_json::json;

use super::{
    agents,
    args::{parse_args, Flags},
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
    selector,
};
use crate::cleanup::{CLEANUP_ENDPOINT, CLEANUP_GRANTS_ENDPOINT};

const HELP: &str = "Preview safe disk and chat cleanup, manage owner-granted archive scopes, and restore archived chats.

USAGE
  ghostex cleanup preview [--kind all|chats|disk] [--project-id <id>] [--scope gbot_routine_chats|retired_backups|finished_team_chats|all] [--bot <bot>] [--no-backups] [--computer <name>] [--json]
  ghostex cleanup archive [--dry-run | --apply] [--project-id <id>] [--scope gbot_routine_chats|retired_backups|finished_team_chats|all] [--bot <bot>] [--chat <ref>] [--computer <name>] [--json]
  ghostex cleanup restore <session-ref> [--computer <name>] [--json]
  ghostex cleanup grant --to chief --scope gbot_routine_chats|retired_backups|finished_team_chats [--target *|bot:<id>|project:<id>] [--expires-hours <n>] [--reason \"<text>\"] [--json]
  ghostex cleanup grants [--active] [--json]
  ghostex cleanup revoke <grant-id> [--json]
  ghostex cleanup policy [--archived-days <n>] [--backup-days <n>] [--scratch-days <n>] [--cache-days <n>] [--auto-categories <csv>] [--json]

Notes:
  - `preview` is always read-only and never deletes files, worktrees, or branches.
  - `archive` defaults to `--dry-run` unless `--apply` is explicitly passed; archived chats stay
    in Quick Access > Sessions > Closed and restorable with `ghostex cleanup restore`.
  - `grant`, `revoke`, and `policy` updates require the owner at their own device.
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
        "preview" => {
            let mut params = json!({
                "op": "preview",
                "kind": parsed.flags.text("kind").unwrap_or_else(|| "all".to_string()),
                "includeBackups": !parsed.flags.truthy("noBackups"),
            });
            if let Some(pid) = parsed.flags.text("projectId") {
                params["projectId"] = json!(pid);
            }
            if let Some(scope) = parsed.flags.text("scope") {
                params["scope"] = json!(scope);
            }
            if let Some(bot) = parsed.flags.text("bot") {
                params["bot"] = json!(bot);
            }
            let res = call_gxserver_rpc(CLEANUP_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            if let Some(chats) = res.get("chats").filter(|v| !v.is_null()) {
                let c = &chats["counts"];
                println!(
                    "Chats preview (dry run): {} eligible, {} held, {} protected",
                    c["eligible"].as_u64().unwrap_or(0),
                    c["held"].as_u64().unwrap_or(0),
                    c["protected"].as_u64().unwrap_or(0)
                );
            }
            if let Some(disk) = res.get("disk").filter(|v| !v.is_null()) {
                let c = &disk["counts"];
                println!(
                    "Disk preview (read-only): {} eligible ({} bytes), {} held, {} protected ({} bytes)",
                    c["eligible"].as_u64().unwrap_or(0),
                    disk["estimatedRecoverableBytes"].as_u64().unwrap_or(0),
                    c["held"].as_u64().unwrap_or(0),
                    c["protected"].as_u64().unwrap_or(0),
                    disk["protectedBytes"].as_u64().unwrap_or(0),
                );
            }
            Ok(())
        }
        "archive" => {
            let apply = parsed.flags.truthy("apply") && !parsed.flags.truthy("dryRun");
            let mut params = json!({
                "op": "archiveChats",
                "apply": apply,
                "dryRun": !apply,
            });
            if let Some(pid) = parsed.flags.text("projectId") {
                params["projectId"] = json!(pid);
            }
            if let Some(scope) = parsed.flags.text("scope") {
                params["scope"] = json!(scope);
            }
            if let Some(bot) = parsed.flags.text("bot") {
                params["bot"] = json!(bot);
            }
            let mut chats: Vec<String> = Vec::new();
            if let Some(c) = parsed.flags.text("chat") {
                chats.push(c);
            }
            for r in &parsed.rest {
                if !r.trim().is_empty() {
                    chats.push(r.trim().to_string());
                }
            }
            if !chats.is_empty() {
                params["chats"] = json!(chats);
            }
            let res = call_gxserver_rpc(CLEANUP_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            if res["dryRun"].as_bool().unwrap_or(true) {
                let c = &res["counts"];
                println!(
                    "Archive dry run (nothing changed): {} eligible, {} held, {} protected. Pass --apply to archive eligible chats.",
                    c["eligible"].as_u64().unwrap_or(0),
                    c["held"].as_u64().unwrap_or(0),
                    c["protected"].as_u64().unwrap_or(0),
                );
            } else {
                let c = &res["counts"];
                println!(
                    "Archived {} chat(s); kept {} protected/held; {} failed.",
                    c["archived"].as_u64().unwrap_or(0),
                    c["kept"].as_u64().unwrap_or(0),
                    c["failed"].as_u64().unwrap_or(0),
                );
            }
            Ok(())
        }
        "restore" => {
            let Some(reference) = parsed
                .rest
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex cleanup restore <session-ref> [--json]".into(),
                ));
            };
            let target_flags = agents::inventory_flags(&flags, reference)?;
            let session = selector::resolve_live_or_closed_session(reference, &target_flags)?;
            let res = call_gxserver_rpc(
                CLEANUP_ENDPOINT,
                &json!({
                    "op": "restoreChat",
                    "projectId": session["projectId"],
                    "sessionId": session["sessionId"],
                    "reason": "cleanup.restore",
                }),
                &target_flags,
            )?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!(
                "Restored archived chat -> {}:{}",
                agents::text(&res, "projectId"),
                agents::text(&res, "sessionId")
            );
            Ok(())
        }
        "grant" => {
            let scope = parsed.flags.text("scope").ok_or_else(|| {
                CliError::Other(
                    "Pass --scope gbot_routine_chats|retired_backups|finished_team_chats.".into(),
                )
            })?;
            let mut params = json!({
                "op": "grant",
                "granteeRole": parsed.flags.text("to").unwrap_or_else(|| "chief".to_string()),
                "scopeKind": scope,
                "scopeTarget": parsed.flags.text("target").unwrap_or_else(|| "*".to_string()),
                "reason": parsed.flags.text("reason").unwrap_or_default(),
            });
            if let Some(value) = parsed.flags.text("expiresHours") {
                params["expiresHours"] = json!(value
                    .parse::<u64>()
                    .ok()
                    .filter(|v| (1..=8760).contains(v))
                    .ok_or_else(|| CliError::Other("Use 1 to 8760 hours for the grant.".into()))?);
            }
            let res = call_gxserver_rpc(CLEANUP_GRANTS_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let g = &res["grant"];
            println!(
                "Granted {} ({} on {}, actions=archive)",
                agents::text(g, "grantId"),
                agents::text(g, "scopeKind"),
                agents::text(g, "scopeTarget")
            );
            Ok(())
        }
        "grants" => {
            let res = call_gxserver_rpc(
                CLEANUP_GRANTS_ENDPOINT,
                &json!({ "op": "list", "activeOnly": parsed.flags.truthy("active") }),
                &flags,
            )?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            let grants = res["grants"].as_array().cloned().unwrap_or_default();
            if grants.is_empty() {
                println!("No cleanup archive grants.");
            } else {
                for g in grants {
                    println!(
                        "{}  {} -> {} ({}) active={}",
                        agents::text(&g, "grantId"),
                        agents::text(&g, "granteeRole"),
                        agents::text(&g, "scopeKind"),
                        agents::text(&g, "scopeTarget"),
                        g["active"].as_bool().unwrap_or(false)
                    );
                }
            }
            Ok(())
        }
        "revoke" => {
            let Some(gid) = parsed
                .rest
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            else {
                return Err(CliError::Other(
                    "Usage: ghostex cleanup revoke <grant-id> [--json]".into(),
                ));
            };
            let res = call_gxserver_rpc(
                CLEANUP_GRANTS_ENDPOINT,
                &json!({ "op": "revoke", "grantId": gid }),
                &flags,
            )?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!(
                "Grant {gid}: {}",
                if res["revoked"].as_bool().unwrap_or(false) {
                    "revoked"
                } else {
                    "already inactive or not found"
                }
            );
            Ok(())
        }
        "policy" => {
            let mut params = json!({ "op": "policy" });
            if let Some(d) = parsed
                .flags
                .text("archivedDays")
                .and_then(|s| s.parse::<u64>().ok())
            {
                params["archivedChatRetentionDays"] = json!(d);
            }
            if let Some(d) = parsed
                .flags
                .text("backupDays")
                .and_then(|s| s.parse::<u64>().ok())
            {
                params["backupRetentionDays"] = json!(d);
            }
            if let Some(d) = parsed
                .flags
                .text("scratchDays")
                .and_then(|s| s.parse::<u64>().ok())
            {
                params["scratchRetentionDays"] = json!(d);
            }
            if let Some(d) = parsed
                .flags
                .text("cacheDays")
                .and_then(|s| s.parse::<u64>().ok())
            {
                params["cacheRetentionDays"] = json!(d);
            }
            if let Some(cats) = parsed.flags.text("autoCategories") {
                let list: Vec<String> = cats
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                params["autoCleanupCategories"] = json!(list);
            }
            let res = call_gxserver_rpc(CLEANUP_ENDPOINT, &params, &flags)?;
            if json_out {
                print_json(&res);
                return Ok(());
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&res["policy"]).unwrap_or_default()
            );
            Ok(())
        }
        other => Err(CliError::Other(format!(
            "Unknown cleanup command `{other}`. Run `ghostex cleanup --help`."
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
