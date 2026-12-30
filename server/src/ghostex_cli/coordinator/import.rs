//! `ghostex coordinator import <from-coordinator-ref>`: move open work from a v1 (or other)
//! coordinator into a v2 coordinator without copying its instructions, memory rules, or overrides.

use serde_json::{json, Value};

use super::command::{resolve_thread_session, server_flags, target_coordinator};
use crate::ghostex_cli::{
    agents,
    args::ParsedArgs,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

pub(super) fn run(parsed: &ParsedArgs) -> CliResult<()> {
    let swallowed_ref = [
        "dryRun",
        "includeSleeping",
        "skipSleeping",
        "includeParked",
        "carryNotesRef",
        "noPage",
        "noNote",
        "json",
    ]
    .iter()
    .find_map(|key| {
        parsed
            .flags
            .string_value(key)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    });
    let Some(from_ref) = parsed
        .rest
        .first()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .or(swallowed_ref)
    else {
        return Err(CliError::Other(
            "Usage: ghostex coordinator import <from-coordinator-ref> [--dry-run] [--include-sleeping | --skip-sleeping] [--no-page] [--no-note] [--coordinator <ref>] [--json]".into(),
        ));
    };
    let include_sleeping = parsed.flags.truthy("includeSleeping");
    let skip_sleeping = parsed.flags.truthy("skipSleeping");
    if include_sleeping && skip_sleeping {
        return Err(CliError::Other(
            "Pass either --include-sleeping or --skip-sleeping, not both.".into(),
        ));
    }
    let dry_run = parsed.flags.truthy("dryRun");
    let include_parked = parsed.flags.truthy("includeParked");
    let carry_notes_ref = parsed.flags.truthy("carryNotesRef");
    let carry_notes: Vec<u64> = parsed
        .flags
        .text("carryNotes")
        .map(|raw| {
            raw.split(',')
                .filter_map(|s| s.trim().parse::<u64>().ok())
                .filter(|n| *n > 0)
                .collect()
        })
        .unwrap_or_default();
    let handoff_id = parsed.flags.text("handoff");
    let no_page = parsed.flags.truthy("noPage");
    let no_note = parsed.flags.truthy("noNote");
    let json_out = parsed.flags.truthy("json");

    let (dest, flags) = target_coordinator(parsed)?;
    let (source, _) = resolve_thread_session(from_ref, &server_flags(&parsed.flags))?;

    let mut req = json!({
        "projectId": dest["projectId"],
        "sessionId": dest["sessionId"],
        "fromProjectId": source["projectId"],
        "fromSessionId": source["sessionId"],
        "dryRun": dry_run,
        "includeSleeping": include_sleeping,
        "skipSleeping": skip_sleeping,
        "includeParked": include_parked,
        "carryNotes": carry_notes,
        "carryNotesRef": carry_notes_ref,
        "noPage": no_page,
        "noNote": no_note,
    });
    if let Some(hid) = handoff_id {
        req["handoffId"] = json!(hid);
    }
    let result = call_gxserver_rpc(
        crate::coordinators::IMPORT_COORDINATOR_WORK_ENDPOINT,
        &req,
        &flags,
    )?;

    if json_out {
        print_json(&result);
        return Ok(());
    }

    if result["pendingApproval"] == true {
        let msg = result
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Waiting for user confirmation before taking over. Nothing has moved yet.");
        println!("{msg}");
        return Ok(());
    }

    let from_title = agents::text(&result["from"], "title");
    let from_global = agents::text(&result["from"], "globalRef");
    let from_ver = agents::text(&result["from"], "version");
    let to_title = agents::text(&result["to"], "title");
    let to_global = agents::text(&result["to"], "globalRef");
    let counts = &result["counts"];
    let total = counts["totalMoved"].as_u64().unwrap_or(0);

    if dry_run {
        println!(
            "Dry run (nothing changed): would import from \"{from_title}\" ({from_global}, {from_ver}) into \"{to_title}\" ({to_global}):"
        );
    } else if total == 0 {
        println!(
            "Nothing open to import from \"{from_title}\" ({from_global}, {from_ver}) into \"{to_title}\" ({to_global})."
        );
    } else {
        println!(
            "Imported open work from \"{from_title}\" ({from_global}, {from_ver}) into \"{to_title}\" ({to_global}):"
        );
    }

    print_group(&result["workItems"], "Work items", |row| {
        let to = agents::text(row, "to");
        let from = agents::text(row, "from");
        let status = agents::text(row, "status");
        let title = agents::text(row, "title");
        format!("{to} (was {from}, {status}): {title}")
    });
    print_group(&result["threads"], "Threads", |row| {
        let title = agents::text(row, "title");
        let state = agents::text(row, "state");
        let tref = agents::text(row, "ref");
        let remote = if row["remote"] == true {
            ", remote"
        } else {
            ""
        };
        format!("{title} ({state}{remote}, {tref})")
    });
    print_group(&result["todos"], "Open asks / to-dos", |row| {
        let tag = agents::text(row, "tag");
        let title = agents::text(row, "title");
        match row["fromTag"].as_str() {
            Some(old) => format!("{tag} (was {old}): {title}"),
            None => format!("{tag}: {title}"),
        }
    });
    print_group(
        &result["forms"],
        "Question forms (each becomes a Live page)",
        |row| {
            let title = agents::text(row, "title");
            let tags = row["tags"]
                .as_array()
                .map(|tags| tags.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                .unwrap_or_default()
                .join(", ");
            match row["url"].as_str() {
                Some(url) => format!("{tags}: [{title}]({url})"),
                None if row["textMissing"] == true => {
                    format!("{tags}: {title} (a to-do: its text can't be read back)")
                }
                None => format!("{tags}: {title}"),
            }
        },
    );
    print_group(&result["pages"], "Live pages", |row| {
        let title = agents::text(row, "title");
        let kind = agents::text(row, "kind");
        let url = agents::text(row, "url");
        format!("[{title}]({url}) ({kind})")
    });
    print_group(
        &result["comingPages"],
        "Coming pages (In progress)",
        |row| agents::text(row, "title").to_string(),
    );
    print_group(
        &result["suggestions"],
        "Suggestions (added to Later)",
        |row| {
            format!(
                "{} (from {}): {}",
                agents::text(row, "to"),
                agents::text(row, "from"),
                agents::text(row, "title")
            )
        },
    );
    print_group(&result["reminders"], "Reminders (added to Later)", |row| {
        format!(
            "{} (from {}): {}",
            agents::text(row, "to"),
            agents::text(row, "from"),
            agents::text(row, "title")
        )
    });
    print_group(
        &result["scheduledReminders"],
        "Scheduled reminders",
        |row| {
            format!(
                "{}: {} (due {})",
                agents::text(row, "tag"),
                agents::text(row, "message"),
                agents::text(row, "dueAt")
            )
        },
    );
    print_group(&result["statuses"], "Unread statuses", |row| {
        format!(
            "{}: {}",
            agents::text(row, "to"),
            agents::text(row, "title")
        )
    });

    if let Some(sleeping) = result["skippedSleepingThreads"]
        .as_array()
        .filter(|arr| !arr.is_empty())
    {
        println!(
            "Sleeping threads left behind ({}): pass --include-sleeping to move them too.",
            sleeping.len()
        );
    }

    if let Some(skipped) = result.pointer("/receipt/skipped").and_then(Value::as_array) {
        let extra_skipped: Vec<&Value> = skipped
            .iter()
            .filter(|row| !matches!(row["kind"].as_str(), Some("policy" | "thread" | "workItem")))
            .collect();
        if !extra_skipped.is_empty() {
            println!("Skipped ({}):", extra_skipped.len());
            for row in extra_skipped {
                println!("  - {}", format_skipped_row(row));
            }
        }
    }
    if let Some(blocked) = result
        .pointer("/receipt/blocked")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
    {
        println!("Blocked ({}):", blocked.len());
        for row in blocked {
            println!(
                "  - {} ({}): {} [{}]",
                agents::text(row, "id"),
                agents::text(row, "kind"),
                agents::text(row, "title"),
                agents::text(row, "reason"),
            );
        }
    }

    if let Some(merged) = result.get("mergedFromV2").filter(|v| v.is_object()) {
        let mut parts = Vec::new();
        if merged["goalAdded"] == true {
            parts.push("goal".to_string());
        }
        if merged["instructionsAdded"] == true {
            parts.push("instructions".to_string());
        }
        let notes = merged["memoryNotesAdded"].as_u64().unwrap_or(0);
        if notes > 0 {
            parts.push(format!(
                "{notes} memory note{}",
                if notes == 1 { "" } else { "s" }
            ));
        }
        let rules = merged["standingRulesAdded"].as_u64().unwrap_or(0);
        if rules > 0 {
            parts.push(format!(
                "{rules} standing rule{}",
                if rules == 1 { "" } else { "s" }
            ));
        }
        let outcomes = merged["itemOutcomesMoved"].as_u64().unwrap_or(0);
        if outcomes > 0 {
            parts.push(format!(
                "{outcomes} item target{}",
                if outcomes == 1 { "" } else { "s" }
            ));
        }
        if !parts.is_empty() {
            println!(
                "Merged into main coordinator (kept own goal and Control panel settings): {} (each attributed to \"{from_title}\").",
                parts.join(", ")
            );
        }
    }

    let policy = &result["skippedPolicy"];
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

    if let Some(page) = result["summaryPage"].as_object() {
        let title = page
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Import summary");
        let url = page.get("url").and_then(Value::as_str).unwrap_or("");
        println!("Summary Live page: [{title}]({url})");
    }
    if !dry_run && total > 0 {
        println!(
            "Old coordinator note: {}",
            agents::text(&result, "oldCoordinatorNotified")
        );
    }
    if let Some(warnings) = result["warnings"].as_array() {
        for warning in warnings {
            if let Some(text) = warning.as_str() {
                println!("Warning: {text}");
            }
        }
    }
    Ok(())
}

fn print_group(list: &Value, heading: &str, format_row: impl Fn(&Value) -> String) {
    let Some(items) = list.as_array().filter(|arr| !arr.is_empty()) else {
        return;
    };
    println!("{heading} ({}):", items.len());
    for row in items {
        println!("  - {}", format_row(row));
    }
}

fn format_skipped_row(row: &Value) -> String {
    let id = agents::text(row, "id");
    let kind = match agents::text(row, "kind") {
        "scheduledReminder" => "scheduled reminder",
        "queuedPrompt" => "queued message",
        "delayedSend" => "delayed send",
        "agentDelivery" => "pending delivery",
        other => other,
    };
    let title = agents::text(row, "title");
    let reason = match agents::text(row, "reason") {
        "requiresOwnerOrUpgrade" => "stays with the old coordinator",
        other => other,
    };
    format!("{id} ({kind}): {title}, {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_skipped_row_uses_plain_words_for_owner_only_reminders() {
        let row = json!({
            "id": "rem-2",
            "kind": "scheduledReminder",
            "title": "Follow up on 14.4.0 release (due 2026-12-28T06:07:01Z)",
            "reason": "requiresOwnerOrUpgrade",
        });
        assert_eq!(
            format_skipped_row(&row),
            "rem-2 (scheduled reminder): Follow up on 14.4.0 release (due 2026-12-28T06:07:01Z), stays with the old coordinator"
        );
    }
}
