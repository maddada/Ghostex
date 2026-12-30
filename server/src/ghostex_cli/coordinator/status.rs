//! `ghostex coordinator status` in parts: the compact snapshot a plain `status` prints, and
//! `status threads`, `status memory`, `status usage` and `coordinator thread <ref>` (the brief on
//! one thread). `status --full` is the whole view as before (command.rs `print_status`), and
//! `--json` stays complete.
//!
//! CDXC:Coordinators 2026-11-22 DECISION:
//! User, on the context-bloat page (Q4390-era fixes, "coordinator status: what the default
//! prints"), picked A, the compact snapshot: what needs a look, usage room, live threads and
//! counts, about 0.7 KB in the same shape every time. Status printed 27 KB, 93% of it every
//! memory note and every sleeping thread's last report, and coordinators ran it at every request
//! and after each compaction. The rest moved to focused parts, read only when needed.
//! A report Ghostex already forwarded to the coordinator's chat is not printed again: `thread
//! <ref>` gives its state, account, the report's headline and its section names (4.1 KB of
//! `read-session-chat --last 2` became about 0.4 KB).
//! SEE-ALSO: server/src/coordinators/playbook.md ("Start of a request", "While threads run"),
//! server/src/ghostex_cli/coordinator/item.rs (`turn_problems`), usage_room.rs.

use serde_json::{json, Value};

use super::command::{
    flag_text, read_view, read_view_with_options, resolve_thread_session, server_flags,
};
use super::{item, usage_room};
use crate::ghostex_cli::{
    agents,
    args::{Flags, ParsedArgs},
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

/// The thread states the compact snapshot lists one by one, in this order; the rest are counted.
const LIVE: [&str; 4] = ["waiting", "finished", "working", "unreachable"];

/// A thread's short name: its session id here, its whole reference on another computer.
fn short_ref(thread: &Value) -> &str {
    if agents::text(thread, "computer").is_empty() {
        let id = agents::text(thread, "sessionId");
        if !id.is_empty() {
            return id;
        }
    }
    agents::text(thread, "globalRef")
}

fn threads_of(view: &Value) -> Vec<Value> {
    view["threads"].as_array().cloned().unwrap_or_default()
}

fn done_count(view: &Value, threads: &[Value]) -> usize {
    if view["threadsTruncated"] == true {
        view["resolvedThreadCount"].as_u64().unwrap_or(0) as usize
    } else {
        count(threads, "done")
    }
}

fn count(threads: &[Value], state: &str) -> usize {
    threads
        .iter()
        .filter(|thread| agents::text(thread, "state") == state)
        .count()
}

/// "12m", "3h 5m" since an RFC 3339 time.
fn age(at: &str) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    let minutes = chrono::Utc::now()
        .signed_duration_since(at)
        .num_minutes()
        .max(0);
    Some(match minutes {
        0 => "under a minute".to_string(),
        1..=119 => format!("{minutes}m"),
        120..=2879 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d", minutes / 1440),
    })
}

fn local_time(at: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(at).ok().map(|at| {
        at.with_timezone(&chrono::Local)
            .format("%b %-d %H:%M")
            .to_string()
    })
}

fn headline(text: &str, max: usize) -> String {
    crate::coordinators::report_headline(text, max)
}

/// The thread's latest `ghostex coordinator note` text when it is newer than its last final report.
fn push_note_since_report(thread: &Value) -> Option<&str> {
    let note = agents::text(thread, "lastNote");
    if note.is_empty() {
        return None;
    }
    let note_at = agents::text(thread, "lastNoteAt");
    let reported_at = agents::text(thread, "reportedAt");
    if !reported_at.is_empty() && !note_at.is_empty() && note_at <= reported_at {
        return None;
    }
    Some(note)
}

/// One live thread on one line: state, short ref, title and what to know about it now.
fn thread_line(thread: &Value) -> String {
    let state = agents::text(thread, "state");
    let title = match agents::text(thread, "title") {
        "" => "(untitled)",
        title => title,
    };
    if let Some(detail) = thread["taskWait"].as_str() {
        return format!("  {:<6} {title}  {detail}", short_ref(thread));
    }
    let mut line = format!("  {state:<8} {:<6} {}", short_ref(thread), title);
    match state {
        "working" => {
            let mut clock = Vec::new();
            if let Some(since) = age(agents::text(thread, "workingStartedAt")) {
                clock.push(since);
            }
            if let Some(output) = age(agents::text(thread, "lastOutputAt")) {
                clock.push(format!("output {output} ago"));
            }
            if !clock.is_empty() {
                line.push_str(&format!("  ({})", clock.join(", ")));
            }
            if let Some(note) = push_note_since_report(thread) {
                line.push_str(&format!("  pushed: {}", headline(note, 70)));
            }
            if thread["stalled"] == true {
                line.push_str(if thread["stuck"] == true {
                    "  NOT MOVING after Ghostex's nudge: heal it"
                } else {
                    "  quiet: no new output"
                });
            }
        }
        "waiting" => {
            let waiting_for = agents::text(thread, "waitingFor");
            if !waiting_for.is_empty() {
                line.push_str(&format!(": {}", headline(waiting_for, 100)));
            }
        }
        "finished" => {
            let report = agents::text(thread, "lastReport");
            if !report.is_empty() {
                line.push_str(&format!(": {}", headline(report, 80)));
            }
        }
        _ => {}
    }
    line
}

/// The work items, for "Needs a look"; `None` when they can't be read.
fn read_work(view: &Value, flags: &Flags) -> Option<Value> {
    let coordinator = &view["coordinator"];
    call_gxserver_rpc(
        "/api/coordinatorWork",
        &json!({
            "op": "list",
            "all": false,
            "projectId": coordinator["projectId"],
            "sessionId": coordinator["sessionId"],
        }),
        flags,
    )
    .ok()
}

/// "W858 not being worked on · 3 due a recheck (W264, W328, W365)": the end-of-turn problems
/// grouped by kind, and the threads that need the coordinator.
fn needs_look(view: &Value, work: Option<&Value>) -> Vec<String> {
    let mut parts = Vec::new();
    if let Some(work) = work {
        let problems = item::turn_problems(work);
        for (kind, _, words, _) in item::PROBLEM_KINDS {
            let refs: Vec<&str> = problems
                .iter()
                .filter(|problem| problem.kind == kind)
                .map(|problem| problem.reference.as_str())
                .collect();
            parts.push(match refs.as_slice() {
                [] => continue,
                [one] => format!("{one} {words}"),
                many if many.len() <= 4 => format!("{} {words} ({})", many.len(), many.join(", ")),
                many => format!("{} {words} ({}, …)", many.len(), many[..3].join(", ")),
            });
        }
        let asks = work["asks"].as_array().map_or(0, Vec::len);
        if asks > 0 {
            parts.push(format!(
                "{asks} ask{} open for the user",
                if asks == 1 { "" } else { "s" }
            ));
        }
    }
    let threads = threads_of(view);
    let waiting = count(&threads, "waiting");
    if waiting > 0 {
        parts.push(format!(
            "{waiting} thread{} waiting on you",
            if waiting == 1 { "" } else { "s" }
        ));
    }
    let finished = count(&threads, "finished");
    if finished > 0 {
        parts.push(format!(
            "{finished} finished thread{} to resolve",
            if finished == 1 { "" } else { "s" }
        ));
    }
    parts
}

/// Prints unpasted Live pages with their short ID, title, and Q tags (Q677) when any exist.
fn print_unpasted_pages(work: &Value) {
    let format_row = |page: &Value| -> Option<String> {
        let id = agents::text(page, "id");
        if id.is_empty() {
            return None;
        }
        let short_id: String = id.chars().take(8).collect();
        let title = match agents::text(page, "title") {
            "" => "Live page",
            title => title,
        };
        let tags: Vec<String> = page["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let tag_label = if tags.is_empty() {
            String::new()
        } else {
            format!(
                " ({})",
                ghostex_gx_chat_core::transcript::open_questions::tag_range(&tags)
            )
        };
        Some(format!("  {short_id}  \"{title}\"{tag_label}"))
    };
    let unpasted: Vec<String> = work["unpastedPages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(format_row)
        .collect();
    if !unpasted.is_empty() {
        println!(
            "Unpasted Live pages (added to Needs you automatically; paste their ```visual block or run `ghostex page retire <id>`):"
        );
        for line in unpasted {
            println!("{line}");
        }
    }
    let pending: Vec<String> = work["pendingPastePages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(format_row)
        .collect();
    if !pending.is_empty() {
        println!("Published this turn (paste their ```visual block in your reply):");
        for line in pending {
            println!("{line}");
        }
    }
    let unlinked: Vec<String> = work["unlinkedPages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|page| {
            let url = agents::text(page, "url").trim();
            if url.is_empty() {
                return None;
            }
            let title = agents::text(page, "title");
            let title = if title.is_empty() { "Live page" } else { title };
            let bucket = agents::text(page, "bucket");
            let thread = agents::text(page, "threadTitle");
            let mut meta = Vec::new();
            if !bucket.is_empty() {
                meta.push(bucket.to_string());
            }
            if page["requested"] == true {
                meta.push("requested".to_string());
            }
            if !thread.is_empty() {
                meta.push(format!("from {thread}"));
            }
            let suffix = if meta.is_empty() {
                String::new()
            } else {
                format!(" ({})", meta.join(", "))
            };
            Some(format!("  - [{title}]({url}){suffix}"))
        })
        .collect();
    if !unlinked.is_empty() {
        println!("Unlinked Live pages (link in your next reply):");
        for line in unlinked {
            println!("{line}");
        }
    }
    let recent: Vec<String> = work["recentPages"]
        .as_array()
        .into_iter()
        .flatten()
        .take(5)
        .filter_map(|page| {
            let url = agents::text(page, "url").trim();
            if url.is_empty() {
                return None;
            }
            let title = agents::text(page, "title");
            let title = if title.is_empty() { "Live page" } else { title };
            let status = agents::text(page, "status");
            let thread = agents::text(page, "fromThread");
            let mut meta = Vec::new();
            if !status.is_empty() {
                meta.push(status.to_string());
            }
            if page["requested"] == true {
                meta.push("requested".to_string());
            }
            if !thread.is_empty() {
                meta.push(format!("from {thread}"));
            }
            let suffix = if meta.is_empty() {
                String::new()
            } else {
                format!(" ({})", meta.join(", "))
            };
            Some(format!("  - [{title}]({url}){suffix}"))
        })
        .collect();
    if !recent.is_empty() {
        println!("Recent Live pages:");
        for line in recent {
            println!("{line}");
        }
    }
}

/// The plain `coordinator status`: the compact snapshot (about 0.7 KB).
pub(super) fn print_compact(view: &Value, flags: &Flags) {
    for key in ["playbookNotice", "networkNotice"] {
        let notice = agents::text(view, key);
        if !notice.is_empty() {
            println!("{notice}");
        }
    }
    let coordinator = &view["coordinator"];
    let goal = agents::text(coordinator, "goal");
    let instructions = agents::text(coordinator, "instructions");
    // The version is answered by gxserver from 2026-12-07 on (coordinators/versions.rs).
    let version = agents::text(coordinator, "version");
    println!(
        "Coordinator: {} ({}){} · {} · {}",
        agents::text(coordinator, "title"),
        agents::text(coordinator, "sessionId"),
        if version.is_empty() {
            String::new()
        } else {
            format!(" · Coordinator {version}")
        },
        if goal.is_empty() {
            "goal not set".to_string()
        } else {
            format!("goal: {}", headline(goal, 80))
        },
        match instructions
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count()
        {
            0 => "no standing instructions".to_string(),
            1 => "1 line of standing instructions (status memory)".to_string(),
            lines => format!("{lines} lines of standing instructions (status memory)"),
        }
    );
    // A new coordinator's first reply line (settings.rs `first_reply_line`, Q404).
    let first_reply = agents::text(view, "firstReplyLine");
    if !first_reply.is_empty() {
        println!("First reply: start your first reply with these lines, word for word, then do what the user asked:");
        for line in first_reply.lines() {
            println!("  {line}");
        }
    }
    let work = read_work(view, flags);
    let look = needs_look(view, work.as_ref());
    if look.is_empty() {
        println!("Needs a look: nothing");
    } else {
        println!("Needs a look: {}", look.join(" · "));
    }
    if let Some(work) = work.as_ref() {
        print_unpasted_pages(work);
    }
    if !view["usageRoom"].is_null() {
        usage_room::print_compact(&view["usageRoom"]);
    }
    let threads = threads_of(view);
    let done_total = done_count(view, &threads);
    if threads.is_empty() && done_total == 0 {
        println!("Threads: none yet. Start one with: ghostex coordinator start-thread --title \"<title>\" --task \"<brief>\"");
    } else {
        let counts: Vec<String> = LIVE
            .iter()
            .chain(["sleeping", "closed", "done"].iter())
            .filter_map(|state| {
                let n = if *state == "done" {
                    done_total
                } else {
                    count(&threads, state)
                };
                (n > 0).then(|| {
                    format!(
                        "{n} {}",
                        match *state {
                            "unreachable" => "on a computer that isn't connected",
                            other => other,
                        }
                    )
                })
            })
            .collect();
        println!("Threads: {}", counts.join(", "));
        for state in LIVE {
            for thread in threads
                .iter()
                .filter(|thread| agents::text(thread, "state") == state)
            {
                println!("{}", thread_line(thread));
            }
        }
    }
    let shared_rules = coordinator["sharedStandingRules"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let rules = coordinator["standingRules"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    // MEM-3: always show Standing rules in compact status (even when empty) so coordinators
    // discover `rule add` for recurring habits and triggers.
    if shared_rules.is_empty() && rules.is_empty() {
        println!(
            "Standing rules: (none; add recurring habits/triggers with `ghostex coordinator rule add [--shared] --when <trigger> \"<rule>\"`)"
        );
    } else {
        println!(
            "Standing rules ({} shared, {} here):",
            shared_rules.len(),
            rules.len()
        );
        for rule in &shared_rules {
            let id = agents::text(rule, "id");
            let when = agents::text(rule, "when");
            let text = agents::text(rule, "text");
            let state = if rule["confirmed"] == true {
                "active"
            } else {
                "pending confirm"
            };
            println!("  {id} [shared · {when}, {state}]: {text}");
        }
        for rule in &rules {
            let id = agents::text(rule, "id");
            let when = agents::text(rule, "when");
            let text = agents::text(rule, "text");
            let state = if rule["confirmed"] == true {
                "active"
            } else {
                "pending confirm"
            };
            println!("  {id} [{when}, {state}]: {text}");
        }
    }
    let shared_memory = coordinator["sharedMemory"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let memory = coordinator["memory"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let newest = shared_memory
        .iter()
        .chain(memory.iter())
        .filter_map(|note| note["createdAt"].as_str())
        .max()
        .and_then(local_time);
    let shared_part = if shared_memory.is_empty() {
        String::new()
    } else {
        format!(
            "{} shared + ",
            ghostex_gx_protocol::plural(shared_memory.len(), "note", "notes")
        )
    };
    println!(
        "Memory: {shared_part}{}{} (ghostex coordinator status memory prints them)",
        match memory.len() {
            0 => "no local notes".to_string(),
            1 => "1 local note".to_string(),
            n => format!("{n} local notes"),
        },
        newest
            .map(|at| format!(", newest {at}"))
            .unwrap_or_default()
    );
    println!("More: status threads [--sleeping] · status thread <ref> · status memory · status usage · item list --check · accounts status · --full");
}

/// `status memory`: the goal, the standing instructions and every memory note.
pub(super) fn print_memory(view: &Value) {
    let coordinator = &view["coordinator"];
    let goal = agents::text(coordinator, "goal");
    println!("Goal: {}", if goal.is_empty() { "(not set)" } else { goal });
    let instructions = agents::text(coordinator, "instructions");
    if instructions.is_empty() {
        println!("Standing instructions: (none)");
    } else {
        println!("Standing instructions:");
        for line in instructions.lines() {
            println!("  {line}");
        }
    }
    let shared_rules = coordinator["sharedStandingRules"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let shared_memory = coordinator["sharedMemory"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !shared_rules.is_empty() || !shared_memory.is_empty() {
        println!("Shared across this project:");
        if !shared_rules.is_empty() {
            println!("  Shared standing rules ({}):", shared_rules.len());
            for rule in &shared_rules {
                let id = agents::text(rule, "id");
                let when = agents::text(rule, "when");
                let text = agents::text(rule, "text");
                let state = if rule["confirmed"] == true {
                    "active"
                } else {
                    "pending confirm"
                };
                println!("    {id} [{when}, {state}]: {text}");
            }
        }
        if !shared_memory.is_empty() {
            println!(
                "  Shared project memory ({}):",
                ghostex_gx_protocol::plural(shared_memory.len(), "note", "notes")
            );
            for (index, note) in shared_memory.iter().enumerate() {
                let mut suffix = String::new();
                let until = agents::text(note, "until");
                let for_release = agents::text(note, "forRelease");
                if !until.is_empty() {
                    suffix.push_str(&format!(
                        " [{}]",
                        crate::coordinators::format_memory_until_badge(until)
                    ));
                }
                if !for_release.is_empty() {
                    suffix.push_str(&format!(" [for release {for_release}]"));
                }
                let id = match agents::text(note, "id") {
                    "" => format!("PM{}", index + 1),
                    id => id.to_string(),
                };
                println!("    {id}. {}{suffix}", agents::text(note, "text"));
            }
        }
    }
    let rules = coordinator["standingRules"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if rules.is_empty() {
        println!("Standing rules (this coordinator): (none)");
    } else {
        println!("Standing rules (this coordinator, {}):", rules.len());
        for rule in &rules {
            let id = agents::text(rule, "id");
            let when = agents::text(rule, "when");
            let text = agents::text(rule, "text");
            let state = if rule["confirmed"] == true {
                "active"
            } else {
                "pending confirm"
            };
            println!("  {id} [{when}, {state}]: {text}");
        }
    }
    let memory = coordinator["memory"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if memory.is_empty() {
        println!("Memory (this coordinator): (no notes)");
        return;
    }
    println!(
        "Memory (this coordinator, {}):",
        ghostex_gx_protocol::plural(memory.len(), "note", "notes")
    );
    for (index, note) in memory.iter().enumerate() {
        let mut suffix = String::new();
        let until = agents::text(note, "until");
        let for_release = agents::text(note, "forRelease");
        if !until.is_empty() {
            suffix.push_str(&format!(
                " [{}]",
                crate::coordinators::format_memory_until_badge(until)
            ));
        }
        if !for_release.is_empty() {
            suffix.push_str(&format!(" [for release {for_release}]"));
        }
        let id = match agents::text(note, "id") {
            "" => format!("M{}", index + 1),
            id => id.to_string(),
        };
        println!("  {id}. {}{suffix}", agents::text(note, "text"));
    }
}

/// `status threads`: every live thread with its detail; `--sleeping` lists the sleeping ones (one
/// line each, newest report first), `--all` the done ones too.
pub(super) fn print_threads(view: &Value, parsed: &ParsedArgs) {
    let threads = threads_of(view);
    let sleeping = parsed.flags.truthy("sleeping");
    let all = parsed.flags.truthy("all");
    if !sleeping && !all {
        let live: Vec<&Value> = LIVE
            .iter()
            .flat_map(|state| {
                threads
                    .iter()
                    .filter(move |thread| agents::text(thread, "state") == *state)
            })
            .collect();
        if live.is_empty() {
            println!("No live threads.");
        }
        for thread in live {
            println!("{}", thread_line(thread));
            let branch = agents::text(thread, "branch");
            if !branch.is_empty() {
                println!("           branch {branch}");
            }
            if agents::text(thread, "state") == "working"
                && agents::text(thread, "lastReport").is_empty()
            {
                println!(
                    "           task: {}",
                    headline(agents::text(thread, "task"), 160)
                );
            }
        }
        println!(
            "{} sleeping (status threads --sleeping), {} done (--all); status thread <ref> shows one.",
            count(&threads, "sleeping"),
            done_count(view, &threads)
        );
        return;
    }
    let states: &[&str] = if all {
        &["sleeping", "closed", "done"]
    } else {
        &["sleeping"]
    };
    for state in states {
        let mut group: Vec<&Value> = threads
            .iter()
            .filter(|thread| agents::text(thread, "state") == *state)
            .collect();
        if group.is_empty() {
            continue;
        }
        // Newest report first; a thread that never reported sorts by when it started.
        group.sort_by_key(|thread| {
            std::cmp::Reverse(
                match agents::text(thread, "reportedAt") {
                    "" => agents::text(thread, "createdAt"),
                    at => at,
                }
                .to_string(),
            )
        });
        let heading = match *state {
            "sleeping" => "Sleeping",
            "closed" => "Closed",
            _ => "Done",
        };
        println!(
            "{heading} ({}), newest report first; status thread <ref> shows one:",
            group.len()
        );
        for thread in group {
            println!(
                "  {:<6} {}",
                short_ref(thread),
                agents::text(thread, "title")
            );
        }
    }
}

/// The report's section names ("Done", "Untested", "Read this"): its marked or bold headings.
fn report_sections(report: &str) -> Vec<String> {
    let mut sections = Vec::new();
    for line in report.lines() {
        let trimmed = line.trim();
        let rest = trimmed
            .trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '*' && c != '#');
        let name = if let Some(heading) = rest.strip_prefix('#') {
            heading.trim_start_matches('#').trim()
        } else if let Some(inner) = rest.strip_prefix("**").and_then(|r| r.strip_suffix("**")) {
            // A bold line that is its own heading, not a bold phrase opening a bullet.
            if inner.contains("**")
                || trimmed.starts_with('-')
                || trimmed.starts_with('*') && !trimmed.starts_with("**")
            {
                continue;
            }
            inner
        } else {
            continue;
        };
        let name = name.trim().trim_end_matches(':').trim();
        if !name.is_empty() && name.len() <= 40 && !sections.iter().any(|known| known == name) {
            sections.push(name.to_string());
        }
    }
    sections
}

/// The account a session runs on, as "Claude #4", from the roster Ghostex keeps.
fn account_of(global_ref: &str, flags: &Flags) -> Option<String> {
    let roster = call_gxserver_rpc(
        "/api/agentAccounts",
        &json!({ "operation": "roster", "cachedOnly": true }),
        flags,
    )
    .ok()?;
    roster["accounts"]
        .as_array()?
        .iter()
        .find(|row| {
            row["sessions"].as_array().is_some_and(|sessions| {
                sessions
                    .iter()
                    .any(|session| agents::text(session, "globalRef") == global_ref)
            })
        })
        .map(|row| {
            format!(
                "{} #{}",
                match agents::text(row, "provider") {
                    "claude" => "Claude",
                    "codex" => "Codex",
                    other => other,
                },
                agents::text(row, "number")
            )
        })
}

/// The newest tool call in a working thread's chat, as "Bash: Build the server".
fn last_tool_call(global_ref: &str, flags: &Flags) -> Option<String> {
    let chat = crate::ghostex_cli::actions::send_gxserver_cli_action(
        "readSessionChat",
        &json!({ "sessionId": global_ref, "limit": 3, "omitPictures": true }),
        flags,
    )
    .ok()?;
    let call = chat["messages"]
        .as_array()?
        .iter()
        .rev()
        .flat_map(|message| {
            message["blocks"]
                .as_array()
                .into_iter()
                .flatten()
                .rev()
                .collect::<Vec<_>>()
        })
        .find(|block| block["type"] == "tool-call")?;
    let input = &call["input"];
    // Claude's calls carry an object; Codex's `exec` carries its script as one string.
    let words = input.as_str().map(str::trim).unwrap_or_else(|| {
        [
            "description",
            "command",
            "cmd",
            "file_path",
            "path",
            "pattern",
            "prompt",
        ]
        .iter()
        .find_map(|key| input[*key].as_str().filter(|text| !text.trim().is_empty()))
        .unwrap_or_default()
    });
    let name = agents::text(call, "name");
    Some(if words.is_empty() {
        name.to_string()
    } else {
        format!("{name}: {}", headline(words, 90))
    })
}

/// The thread's last report as its chat has it: the stored `lastReport` is cut short, so its size
/// and section names come from the chat's newest assistant text when it starts the same way.
fn full_report(global_ref: &str, stored: &str, flags: &Flags) -> Option<String> {
    let chat = crate::ghostex_cli::actions::send_gxserver_cli_action(
        "readSessionChat",
        &json!({ "sessionId": global_ref, "limit": 2, "omitPictures": true }),
        flags,
    )
    .ok()?;
    let text: String = chat["messages"]
        .as_array()?
        .iter()
        .rev()
        .find(|message| message["role"] == "assistant")?["blocks"]
        .as_array()?
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let start: String = stored.trim().chars().take(40).collect();
    (text.len() > stored.len() && text.trim_start().starts_with(&start)).then_some(text)
}

/// Pending messages waiting in a thread's chat queue (`state == "queued"` or `"sending"`).
fn queued_messages_summary(session: &Value, flags: &Flags) -> Option<(usize, Option<String>)> {
    let result = call_gxserver_rpc(
        "/api/readSessionChatQueue",
        &json!({
            "globalRef": session["globalRef"],
            "projectId": session["projectId"],
            "sessionId": session["sessionId"],
        }),
        flags,
    )
    .ok()?;
    let pending: Vec<&Value> = result["queue"]
        .as_array()?
        .iter()
        .filter(|row| matches!(agents::text(row, "state"), "queued" | "sending"))
        .collect();
    if pending.is_empty() {
        return None;
    }
    let wait_reason = pending.iter().find_map(|row| {
        let reason = agents::text(row, "waitReason").trim();
        (!reason.is_empty()).then(|| reason.to_string())
    });
    Some((pending.len(), wait_reason))
}

/// `coordinator thread <ref>` (also `status thread <ref>`): one thread in a few lines.
pub(super) fn thread_brief(parsed: &ParsedArgs, reference: Option<&str>) -> CliResult<()> {
    let reference = reference.ok_or_else(|| {
        CliError::Other("Usage: ghostex coordinator thread <thread-ref> [--json]".into())
    })?;
    let mut base = server_flags(&parsed.flags);
    if let Some(computer) = flag_text(&parsed.flags, "computer") {
        base.insert_text("computer", &computer);
    }
    let (session, flags) = resolve_thread_session(reference, &base)?;
    // A thread's key reads its coordinator's view (endpoint.rs `resolve_coordinator`). Try open
    // threads first (fast path, WK-3) and fall back to `includeResolved: true` for resolved ones.
    let mut view = read_view(&session, &flags)?;
    let find_thread = |v: &Value| {
        threads_of(v).into_iter().find(|thread| {
            thread["sessionId"] == session["sessionId"]
                && thread["projectId"] == session["projectId"]
        })
    };
    let thread = match find_thread(&view) {
        Some(found) => found,
        None if view["threadsTruncated"] == true => {
            view = read_view_with_options(&session, &flags, true, false)?;
            find_thread(&view).ok_or_else(|| {
                CliError::Other(format!(
                    "{reference} is not a thread of {} ({}). read-session-chat {reference} --last 1 reads it.",
                    agents::text(&view["coordinator"], "title"),
                    agents::text(&view["coordinator"], "globalRef")
                ))
            })?
        }
        None => {
            return Err(CliError::Other(format!(
                "{reference} is not a thread of {} ({}). read-session-chat {reference} --last 1 reads it.",
                agents::text(&view["coordinator"], "title"),
                agents::text(&view["coordinator"], "globalRef")
            )));
        }
    };
    let global_ref = agents::text(&session, "globalRef").to_string();
    let state = agents::text(&thread, "state").to_string();
    let account = account_of(&global_ref, &flags);
    let tool = (state == "working")
        .then(|| last_tool_call(&global_ref, &flags))
        .flatten();
    let queued = queued_messages_summary(&session, &flags);
    let stored = agents::text(&thread, "lastReport").to_string();
    let report = if stored.is_empty() || state == "working" {
        stored
    } else {
        full_report(&global_ref, &stored, &flags).unwrap_or(stored)
    };
    if parsed.flags.truthy("json") {
        let mut out = thread.clone();
        out["ok"] = json!(true);
        out["account"] = json!(account);
        out["lastToolCall"] = json!(tool);
        out["reportSections"] = json!(report_sections(&report));
        out["reportBytes"] = json!(report.len());
        if let Some((count, wait_reason)) = &queued {
            out["queuedCount"] = json!(count);
            if let Some(reason) = wait_reason {
                out["queuedWaitReason"] = json!(reason);
            }
        }
        print_json(&out);
        return Ok(());
    }
    let short = short_ref(&thread).to_string();
    let mut head = format!("{short} {} · {state}", agents::text(&thread, "title"));
    let since = match state.as_str() {
        "working" => agents::text(&thread, "workingStartedAt"),
        _ => match agents::text(&thread, "reportedAt") {
            "" => agents::text(&thread, "createdAt"),
            at => at,
        },
    };
    if let Some(at) = local_time(since) {
        head.push_str(&format!(" since {at}"));
    }
    if let Some(account) = &account {
        head.push_str(&format!(" · on {account}"));
    }
    let branch = agents::text(&thread, "branch");
    if !branch.is_empty() {
        head.push_str(&format!(" · branch {branch}"));
    }
    println!("{head}");
    if state == "working" {
        let output = age(agents::text(&thread, "lastOutputAt"))
            .map(|ago| format!("last output {ago} ago"))
            .unwrap_or_default();
        match &tool {
            Some(tool) => println!(
                "Now: {tool}{}",
                if output.is_empty() {
                    String::new()
                } else {
                    format!(" ({output})")
                }
            ),
            None if !output.is_empty() => println!("Now: {output}"),
            None => {}
        }
        if thread["stalled"] == true {
            println!(
                "{}: ghostex read-text {short} shows its screen.",
                if thread["stuck"] == true {
                    "Not moving even after Ghostex nudged it"
                } else {
                    "No new output for a while"
                }
            );
        }
    }
    if let Some((count, wait_reason)) = &queued {
        let detail = match (state.as_str(), wait_reason.as_deref()) {
            ("working", None) => "queued until its turn ends".to_string(),
            (_, Some(reason)) if reason.contains("current reply") => {
                "queued until its turn ends".to_string()
            }
            (_, Some(reason)) => reason.to_string(),
            (_, None) => "waiting for the agent".to_string(),
        };
        println!(
            "Queued: {count} message{} ({detail})",
            if *count == 1 { "" } else { "s" }
        );
    }
    let waiting_for = agents::text(&thread, "waitingFor");
    if !waiting_for.is_empty() {
        println!("Waiting for you: {}", headline(waiting_for, 240));
    }
    let last_note = agents::text(&thread, "lastNote");
    if !last_note.is_empty() {
        let when = age(agents::text(&thread, "lastNoteAt"))
            .map(|ago| format!(" ({ago} ago)"))
            .unwrap_or_default();
        println!("Last push{when}: {}", headline(last_note, 160));
    }
    if report.is_empty() {
        println!("Task: {}", headline(agents::text(&thread, "task"), 200));
        println!(
            "No report yet. Its chat: ghostex read-session-chat {short} --last 1 --format text"
        );
        return Ok(());
    }
    let size = if report.len() >= 1024 {
        format!("{:.1} KB", report.len() as f64 / 1024.0)
    } else {
        format!("{} B", report.len())
    };
    println!(
        "Last report ({size}, Ghostex forwarded it to your chat): \"{}\"",
        headline(&report, 160)
    );
    let sections = report_sections(&report);
    if !sections.is_empty() {
        println!("  Sections: {}", sections.join(", "));
    }
    println!("Full text: ghostex read-session-chat {short} --last 1 --format text");
    Ok(())
}
