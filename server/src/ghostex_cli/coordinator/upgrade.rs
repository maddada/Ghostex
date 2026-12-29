//! `ghostex coordinator upgrade [<v1-coordinator-ref>]`: one-step v1 -> v2 coordinator upgrade.
//! Starts a v2 coordinator in the same project, imports v1's open work (never its goal, standing
//! instructions, memory rules, or playbook overrides), keeps v1 open as a silenced backup, and
//! tells v1 to stop taking new work and forward anything new to v2.

use serde_json::{json, Value};

use super::command::{flag_text, resolve_session, server_flags};
use crate::ghostex_cli::{
    agents,
    args::ParsedArgs,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

pub(super) fn run(parsed: &ParsedArgs) -> CliResult<()> {
    let swallowed_ref = [
        "now",
        "noImport",
        "includeSleeping",
        "skipSleeping",
        "noPage",
        "noNote",
        "noStart",
        "cancel",
        "json",
    ]
    .iter()
    .find_map(|key| {
        parsed
            .flags
            .string_value(key)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    });

    let explicit_ref = parsed
        .rest
        .first()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(swallowed_ref)
        .or_else(|| flag_text(&parsed.flags, "coordinator"))
        .or_else(|| flag_text(&parsed.flags, "orchestrator"))
        .or_else(|| flag_text(&parsed.flags, "session"));

    let mut base = server_flags(&parsed.flags);
    if let Some(computer) = flag_text(&parsed.flags, "computer") {
        if explicit_ref.is_none() {
            return Err(CliError::Other(
                "--computer needs the coordinator to upgrade: ghostex coordinator upgrade <v1-coordinator-ref> --computer <name>.".into(),
            ));
        }
        base.insert_text("computer", &computer);
    }

    let (source, flags) = match explicit_ref.as_deref() {
        Some(reference) => resolve_session(reference, &base)?,
        None => {
            let caller = agents::caller().map_err(|error| {
                CliError::Other(format!(
                    "{error} Outside an agent session, pass the coordinator to upgrade: ghostex coordinator upgrade <v1-coordinator-ref>."
                ))
            })?;
            let flags = agents::inventory_flags(&base, agents::text(&caller, "globalRef"))?;
            (caller, flags)
        }
    };

    let cancel = parsed.flags.truthy("cancel");
    let now = parsed.flags.truthy("now");
    let no_import = parsed.flags.truthy("noImport");
    let include_sleeping = parsed.flags.truthy("includeSleeping");
    let skip_sleeping = parsed.flags.truthy("skipSleeping");
    let no_page = parsed.flags.truthy("noPage");
    let no_note = parsed.flags.truthy("noNote");
    let no_start = parsed.flags.truthy("noStart");
    let json_out = parsed.flags.truthy("json");

    if !cancel && include_sleeping && skip_sleeping {
        return Err(CliError::Other(
            "Pass either --include-sleeping or --skip-sleeping, not both.".into(),
        ));
    }

    let mut result = call_gxserver_rpc(
        crate::coordinators::CONVERT_COORDINATOR_TO_V2_ENDPOINT,
        &json!({
            "projectId": source["projectId"],
            "sessionId": source["sessionId"],
            "cancel": cancel,
            "now": now,
            "importWork": !no_import,
            "includeSleeping": include_sleeping,
            "skipSleeping": skip_sleeping,
            "noPage": no_page,
            "noNote": no_note,
        }),
        &flags,
    )?;

    if result["status"].as_str() == Some("converted") && !no_start {
        let new_ref = agents::text(&result, "newSessionRef").to_string();
        match call_gxserver_rpc(
            "/api/startSessionProvider",
            &json!({
                "globalRef": new_ref,
                "projectId": result["newProjectId"],
                "sessionId": result["newSessionId"],
            }),
            &flags,
        ) {
            Ok(_) => {
                result["providerStarted"] = json!(true);
            }
            Err(error) => {
                result["providerStarted"] = json!(false);
                result["providerStartError"] = json!(error.to_string());
            }
        }
    }

    if json_out {
        print_json(&result);
        return Ok(());
    }

    match result["status"].as_str() {
        Some("converted") => {
            let old_title = agents::text(&result, "oldTitle");
            let old_ref = agents::text(&result, "oldSessionRef");
            let new_title = agents::text(&result, "newTitle");
            let new_ref = agents::text(&result, "newSessionRef");
            let release = agents::text(&result, "release");
            println!(
                "Upgraded to Coordinator {release}: \"{new_title}\" ({new_ref}). Old v1 stays open as silenced backup \"{old_title}\" ({old_ref})."
            );
            if result["wasMainTransferred"] == true {
                println!("Main coordinator label moved to {new_ref}.");
            }
            if let Some(fb) = result.get("modelFallback").filter(|v| v.is_object()) {
                let model = fb.get("droppedModel").and_then(Value::as_str);
                let effort = fb.get("droppedEffort").and_then(Value::as_str);
                match (model, effort) {
                    (Some(m), Some(e)) => println!(
                        "Note: model and effort fell back to default ({m} / {e} could not be carried)."
                    ),
                    (Some(m), None) => println!(
                        "Note: model fell back to default ({m} could not be carried)."
                    ),
                    (None, Some(e)) => println!(
                        "Note: effort fell back to default ({e} could not be carried)."
                    ),
                    (None, None) => {}
                }
            }
            if let Some(notice) = result.get("approvalNotRaised").and_then(Value::as_str) {
                println!("Note: {notice}");
            }
            if result["importWork"] == false {
                println!(
                    "Open work was not imported (--no-import). Run `ghostex coordinator import {old_ref}` from v2 if needed."
                );
            } else if let Some(err) = result["importError"].as_str() {
                println!(
                    "Warning: automatic import failed ({err}). Run `ghostex coordinator import {old_ref}` from v2."
                );
            } else if let Some(imp) = result.get("import").filter(|v| v.is_object()) {
                print_import_summary(imp);
            }
            println!(
                "Old v1 stop-and-forward note: {}.",
                agents::text(&result, "oldCoordinatorNotified")
            );
            if no_start {
                println!(
                    "New v2 agent not started (--no-start). Open {new_ref} in Ghostex to start it."
                );
            } else if result["providerStarted"] == true {
                println!("New v2 agent started; opening message queued.");
            } else if let Some(err) = result["providerStartError"].as_str() {
                println!(
                    "Warning: created v2 {new_ref}, but its agent did not start ({err}). Open it in Ghostex to start."
                );
            }
        }
        Some("queued") => {
            let busy_coord = result["busyCoordinator"] == true;
            let busy_threads = result["busyThreadCount"].as_u64().unwrap_or(0);
            let reason = match (busy_coord, busy_threads) {
                (true, 0) => "coordinator is working".to_string(),
                (false, 1) => "1 active thread is working".to_string(),
                (false, n) => format!("{n} active threads are working"),
                (true, 1) => "coordinator and 1 active thread are working".to_string(),
                (true, n) => format!("coordinator and {n} active threads are working"),
            };
            println!(
                "Upgrade to v2 queued ({reason}); will run automatically once idle. Pass --now to upgrade immediately, or --cancel to cancel."
            );
        }
        Some("cancelled") => {
            if result["wasQueued"] == true {
                println!("Cancelled queued upgrade to v2; coordinator stays on v1.");
            } else {
                println!("No upgrade to v2 was queued for that coordinator.");
            }
        }
        Some("alreadyConverted") => {
            let new_title = agents::text(&result, "newTitle");
            let new_ref = agents::text(&result, "newSessionRef");
            println!("Already upgraded to v2: \"{new_title}\" ({new_ref}).");
        }
        Some("alreadyV2") => {
            println!("That coordinator is already on v2.");
        }
        _ => print_json(&result),
    }
    Ok(())
}

fn print_import_summary(imp: &Value) {
    let counts = &imp["counts"];
    let total = counts["totalMoved"].as_u64().unwrap_or(0);
    if total == 0 {
        println!("Import: nothing open needed moving.");
    } else {
        let mut parts = Vec::new();
        for (count, singular, plural) in [
            (
                counts["workItems"].as_u64().unwrap_or(0),
                "work item",
                "work items",
            ),
            (counts["threads"].as_u64().unwrap_or(0), "thread", "threads"),
            (
                counts["todos"].as_u64().unwrap_or(0) + counts["forms"].as_u64().unwrap_or(0),
                "open ping",
                "open pings",
            ),
            (
                counts["pages"].as_u64().unwrap_or(0),
                "Live page",
                "Live pages",
            ),
            (
                counts["comingPages"].as_u64().unwrap_or(0),
                "coming page",
                "coming pages",
            ),
            (
                counts["suggestions"].as_u64().unwrap_or(0),
                "suggestion",
                "suggestions",
            ),
            (
                counts["reminders"].as_u64().unwrap_or(0),
                "reminder",
                "reminders",
            ),
            (
                counts["scheduledReminders"].as_u64().unwrap_or(0),
                "scheduled reminder",
                "scheduled reminders",
            ),
            (
                counts["queuedPrompts"].as_u64().unwrap_or(0),
                "queued message",
                "queued messages",
            ),
            (
                counts["statuses"].as_u64().unwrap_or(0),
                "unread status",
                "unread statuses",
            ),
        ] {
            if count > 0 {
                let label = if count == 1 { singular } else { plural };
                parts.push(format!("{count} {label}"));
            }
        }
        println!("Imported: {}.", parts.join(", "));
    }
    if let Some(sleeping) = imp["skippedSleepingThreads"]
        .as_array()
        .filter(|arr| !arr.is_empty())
    {
        println!(
            "Sleeping threads left behind ({}): pass --include-sleeping to move them too.",
            sleeping.len()
        );
    }
    let policy = &imp["skippedPolicy"];
    if let Some(lines) = policy["lines"].as_array().filter(|arr| !arr.is_empty()) {
        println!("Left behind:");
        for line in lines {
            if let Some(text) = line.as_str() {
                println!("  - {text}");
            }
        }
    } else {
        println!(
            "Not copied: {} chars standing instructions, {} memory rule(s), {} chars playbook overrides, {} section override(s).",
            policy["instructionsCharsSkipped"].as_u64().unwrap_or(0),
            policy["memoryRulesSkipped"].as_u64().unwrap_or(0),
            policy["playbookOverridesCharsSkipped"].as_u64().unwrap_or(0),
            policy["sectionOverridesSkipped"].as_u64().unwrap_or(0),
        );
    }
    if let Some(page) = imp["summaryPage"].as_object() {
        let title = page
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Import summary");
        let url = page.get("url").and_then(Value::as_str).unwrap_or("");
        println!("Summary Live page: [{title}]({url})");
    }
    if let Some(warnings) = imp["warnings"].as_array() {
        for warning in warnings {
            if let Some(text) = warning.as_str() {
                println!("Warning: {text}");
            }
        }
    }
}
