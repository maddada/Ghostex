//! The rows a `shells-running` activity draws: one per background task the agent left running.
//!
//! CDXC:SessionChat 2026-10-18 DECISION:
//! User (2026-10-15): background tasks become a pill ("Background" with the running count, after Threads, Tasks and Subagents; extras/chat_pills.rs) that shows what the card showed: one row per task with its clock and (i), "+N more", the command on hover or long-press. This supersedes the card above the composer and its folded "Background tasks" row below. User (2026-10-17, Q260): the pill rides on the working card (extras/working_card.rs), also while the chat is idle. User (2026-10-18): "they should show as menu for each one, let's make the pill itself not expandable at all", so the rows stay the pill's floating menu (a sheet on the phone); this supersedes their 2026-10-17 section in an open card (Q256). The rest of the 2026-10-11 decision stands, as follows. User (2026-10-11): "1 shell still running" was not clear enough for non-technical users. From the mockups they picked "M3" for every count, also one task: one row per task with its own timer, up to three rows and then "+N more". There is no heading line over the rows: "Still running in the background" sits in an (i) left of each row's timer, a tooltip on hover (desktop) and shown on tap or long-press (phone). While a turn runs, the working indicator stays and the Background pill sits beside it, never a replacement (see `working_strip`). A row is titled by the description the agent gave the command, a monitor reads "Watching …", and the command itself shows on hover (desktop) or long-press (phone). When a task ends, the chat's existing finished row reports it (since 2026-10-18 a one-line card like the turn fold, the SessionChat 2026-10-18 DECISION on `SINGLE_LINE_CARD` in apps/desktop/src/app/native_chat/cards.rs); the user later dropped the duration it first gained ("remove exit code 0 and "after 39s" here ... useless info", see `transcript::noise::split_status_summary`).
//!
//! CDXC:SessionChat 2026-10-11 SEE-ALSO:
//! server/src/session_chat_claude_background.rs reads the tasks from Claude's transcript; apps/desktop/src/app/native_chat/working_strip.rs and apps/mobile/app/src/chat/native/cards/WorkingStrip.tsx draw these rows and must match.

use serde_json::{json, Value};

use crate::extras::activity::format_activity_elapsed;
use crate::extras::time::parse_iso_millis;
use crate::state::ChatState;

/// Rows shown before the rest fold into "+N more".
pub const MAX_BACKGROUND_TASK_ROWS: usize = 3;

/// Whether the activity names background tasks whose clocks move.
pub fn has_background_task_clock(activity: &Value) -> bool {
    activity
        .pointer("/background/tasks")
        .and_then(Value::as_array)
        .is_some_and(|tasks| !tasks.is_empty())
}

fn agent_display_name(agent: Option<&str>) -> &'static str {
    match agent.map(str::trim) {
        Some("claude") => "Claude Code",
        Some("openclaude") => "OpenClaude",
        Some("codex") => "Codex",
        Some("opencode") => "OpenCode",
        Some("grok") => "Grok",
        Some("pi") => "Pi",
        Some("omp") => "OMP",
        Some("antigravity") => "Antigravity",
        Some("cursor") => "Cursor",
        Some("hermes") => "Hermes",
        Some("empryo") => "Empryo",
        Some("gemini") => "Gemini",
        Some("copilot") => "Copilot",
        _ => "This agent",
    }
}

/// Whether Ghostex can stop the background work `background` describes, and the plain reason when
/// it cannot. `None` when gxserver did not say (no `stoppable`): then nothing about stopping it is
/// shown.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// Review of GitHub #824. Without the field the chat used to go by the agent's name, so a chat newer than its gxserver (a phone, or another computer's Ghostex, on a server from before "Stop background work") showed the row and a press answered with that server's "requires projectId, sessionId and taskId". gxserver owns the answer: the platform (Windows), the agent, and whether anything running can be stopped at all (watches cannot, server/src/session_details/background.rs).
pub fn stop_support(
    background: Option<&serde_json::Map<String, Value>>,
    agent: Option<&str>,
) -> Option<(bool, Option<String>)> {
    let background = background?;
    if background.get("stoppable")?.as_bool()? {
        return Some((true, None));
    }
    let reason = background
        .get("stopUnsupportedReason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "{} doesn't support stopping background work.",
                agent_display_name(agent)
            )
        });
    Some((false, Some(reason)))
}

/// The background work gxserver described for this chat: the activity's (Claude's footer), or
/// without one the Session details read's, where OpenCode's commands come from.
pub fn background_for_state(state: &ChatState) -> Option<&serde_json::Map<String, Value>> {
    state
        .session
        .terminal_activity
        .as_ref()
        .and_then(|activity| activity.get("background"))
        .and_then(Value::as_object)
        .or_else(|| {
            state
                .extras
                .session_details
                .data
                .as_ref()
                .and_then(|data| data.get("background"))
                .and_then(Value::as_object)
        })
}

/// Stop support for the current chat session.
pub fn stop_support_for_state(state: &ChatState) -> Option<(bool, Option<String>)> {
    stop_support(background_for_state(state), state.session.agent.as_deref())
}

/// Whether `background` still holds work a stop could end: a command, or work the agent counts
/// but did not name. Watches are never stopped from the chat.
pub fn has_stoppable_work(background: &serde_json::Map<String, Value>) -> bool {
    let tasks = background
        .get("tasks")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let count = background.get("count").and_then(Value::as_u64).unwrap_or(0);
    count > tasks.len() as u64 || tasks.iter().any(|task| task["kind"] != "monitor")
}

/// The "Stop background work" menu row model shared by the Background pill menu and the Session
/// details Background tasks card, or `null` when gxserver did not say whether it can be stopped.
pub fn stop_row(
    background: Option<&serde_json::Map<String, Value>>,
    agent: Option<&str>,
    stopping: bool,
) -> Value {
    let Some((stoppable, unsupported_reason)) = stop_support(background, agent) else {
        return Value::Null;
    };
    json!({
        "label": if stopping {
            "Stopping background work\u{2026}"
        } else {
            "Stop background work"
        },
        "iconPath": "titlebar/player-stop.svg",
        "disabled": !stoppable || stopping,
        "stopping": stopping,
        "danger": stoppable && !stopping,
        "reason": unsupported_reason,
        "command": (stoppable && !stopping).then(|| json!({ "type": "stopBackgroundWork" })),
    })
}

/// `{ info, rows: [{ id, prefix, title, command, latestActivity, elapsed }], more, grouped, title,
/// meta, count, stop }` for the strip, `info` being what each row's (i) says, `stop` the Stop
/// background work row or `null` (an older gxserver), and `grouped` whether
/// two or more tasks fold under one "Background tasks" row (`title`, with `meta` its muted count),
/// or `None` when the activity carries no `background` (another kind, or a gxserver that predates
/// the field, whose strip keeps the footer's own label).
pub fn background_tasks(
    activity: &Value,
    agent: Option<&str>,
    stopping: bool,
    now_ms: f64,
    utc_offset_minutes: i32,
) -> Option<Value> {
    let background = activity.get("background")?.as_object()?;
    let tasks: Vec<&Value> = background
        .get("tasks")
        .and_then(Value::as_array)
        .map(|tasks| tasks.iter().collect())
        .unwrap_or_default();
    let count = background
        .get("count")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .max(tasks.len() as u64);
    let info = "Still running in the background";
    let rows: Vec<Value> = tasks
        .iter()
        .take(MAX_BACKGROUND_TASK_ROWS)
        .map(|task| {
            let started = task
                .get("startedAt")
                .and_then(Value::as_str)
                .and_then(|at| parse_iso_millis(at, utc_offset_minutes));
            let latest_activity = task
                .get("latestActivity")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|line| !line.is_empty());
            json!({
                "id": task.get("id").cloned().unwrap_or(Value::Null),
                "prefix": (task.get("kind").and_then(Value::as_str) == Some("monitor"))
                    .then_some("Watching"),
                "title": task.get("title").and_then(Value::as_str).unwrap_or_default(),
                "command": task.get("command").and_then(Value::as_str),
                "latestActivity": latest_activity,
                "elapsed": started
                    .map(|started| format_activity_elapsed(((now_ms - started) / 1_000.0).max(0.0))),
            })
        })
        .collect();
    let hidden = count.saturating_sub(rows.len() as u64);
    let more = match (rows.is_empty(), hidden) {
        (_, 0) => None,
        // Nothing named: the transcript did not record what was started, so only the count is known,
        // and with no row to carry the (i) the line says it itself.
        (true, 1) => Some("1 command still running in the background".to_string()),
        (true, n) => Some(format!("{n} commands still running in the background")),
        (false, n) => Some(format!("+{n} more")),
    };
    let stop = stop_row(Some(background), agent, stopping);
    Some(json!({
        "info": info,
        "rows": rows,
        "more": more,
        "grouped": count >= 2,
        "title": "Background tasks",
        "meta": format!("{count} running"),
        "count": count,
        "stop": stop,
    }))
}
