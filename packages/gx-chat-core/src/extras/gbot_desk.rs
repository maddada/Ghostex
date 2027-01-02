//! A GBot's desk, above every chat of that GBot: one strip that says what it is doing and its next
//! run, which opens into the whole desk (its role, open work, routines, recent results, a memory
//! peek and its newest files). gxserver builds the desk (`coordinatorThreads.gbotDesk`,
//! server/src/gbots/desk.rs); this words the strip and every row once for both renderers.
//!
//! CDXC:GBots 2026-12-11 DECISION in server/src/gbots/desk.rs (the Desk view the user picked so a
//! GBot reads as a teammate, not a coordinator thread). The desk starts folded to its strip so the
//! chat keeps its room; a click opens it, for this chat while it stays open.
//! SEE-ALSO: apps/desktop/src/app/native_chat/gbot_desk.rs (desktop and web),
//! apps/mobile/app/src/chat/native/cards/GbotDesk.tsx (phone).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::effect::Effect;
use crate::state::ChatState;

/// The action that opens or folds the desk: `{type: "setGbotDeskOpen", open}`.
pub const OPEN_COMMAND: &str = "setGbotDeskOpen";

/// The desk as both renderers draw it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GbotDesk {
    pub bot_id: String,
    pub name: String,
    /// The bot's colour (`#rrggbb`) and face (`ghost:<expression>`, `emoji:<emoji>`, `picture`).
    pub color_hex: String,
    pub face: String,
    /// `working`, `waiting`, `idle` or `paused`: the strip's dot.
    pub status: String,
    /// "Working on Inbox sweep", "Waiting on you", "Idle", "Paused".
    pub status_line: String,
    /// "Next: Morning brief · Thu 11 Dec, 09:00", or "" with no running routine.
    pub next_line: String,
    /// The strip's counts on the right: "2 open", "3 routines", "12 notes".
    pub counts: Vec<String>,
    /// Whether the desk is open below the strip.
    pub open: bool,
    /// The open desk's role line ("Research assistant. Finds and sums up sources."), or "".
    pub role: String,
    pub sections: Vec<DeskSection>,
    /// The bot's folder, which the Folder button opens.
    pub folder: String,
}

/// One part of the open desk.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskSection {
    /// `work`, `routines`, `recent`, `memory` or `files`.
    pub id: String,
    pub title: String,
    pub rows: Vec<DeskRow>,
    /// What the section says while it has no rows.
    pub empty: String,
    /// "4 more" when the desk shows only the first rows, else "".
    pub more: String,
}

/// One row of a section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskRow {
    pub title: String,
    /// The second line, or "".
    pub detail: String,
    /// "14:05", "yesterday 14:05", "Thu 11 Dec, 09:00", or "".
    pub when: String,
    /// `good`, `bad`, `muted` or "": the row's small dot.
    pub tone: String,
    /// A file row's path, which a click opens; "" for every other row.
    pub path: String,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn count(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or_default()
}

fn plural(count: u64, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

fn status_line(desk: &Value) -> String {
    let chats = &desk["chats"];
    match text(desk, "status") {
        "paused" => "Paused".to_string(),
        "working" => {
            let working = count(chats, "working");
            match text(desk, "workingOn") {
                "" => "Working".to_string(),
                title if working > 1 => format!("Working on {title} and {} more", working - 1),
                title => format!("Working on {title}"),
            }
        }
        "waiting" => "Waiting on you".to_string(),
        _ => "Idle".to_string(),
    }
}

fn work_section(desk: &Value) -> DeskSection {
    let all = rows(desk, "openWork");
    let total = count(desk, "openWorkTotal").max(all.len() as u64);
    DeskSection {
        id: "work".to_string(),
        title: "Open work".to_string(),
        rows: all
            .iter()
            .map(|row| {
                let (label, tone) = match text(row, "kind") {
                    "question" => ("Question", ""),
                    "problem" => ("Problem", "bad"),
                    _ if text(row, "status") == "reworking" => ("Sent back", ""),
                    _ => ("Work", ""),
                };
                DeskRow {
                    title: text(row, "text").to_string(),
                    detail: format!("{label} · {}", text(row, "id")),
                    when: text(row, "when").to_string(),
                    tone: tone.to_string(),
                    path: String::new(),
                }
            })
            .collect(),
        empty: "Nothing handed to it is waiting.".to_string(),
        more: more(total, all.len()),
    }
}

fn routines_section(desk: &Value) -> DeskSection {
    DeskSection {
        id: "routines".to_string(),
        title: "Routines".to_string(),
        rows: rows(desk, "routines")
            .iter()
            .map(|row| {
                let paused = row["paused"].as_bool() == Some(true);
                let last = match (text(row, "lastStatus"), text(row, "lastWhen")) {
                    ("", _) => String::new(),
                    (status, when) => {
                        // automation_runs statuses (server/src/automations/records.rs).
                        let word = match status {
                            "no_findings" => "Last run quiet",
                            "findings" => "Last run found something",
                            "needs_attention" => "Last run needs you",
                            "failed" => "Last run failed",
                            "running" | "queued" => "Running now",
                            _ => "Last run",
                        };
                        if when.is_empty() {
                            word.to_string()
                        } else {
                            format!("{word} {when}")
                        }
                    }
                };
                let schedule = text(row, "schedule");
                let detail = [schedule, last.as_str()]
                    .iter()
                    .filter(|part| !part.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" · ");
                DeskRow {
                    title: text(row, "name").to_string(),
                    detail,
                    when: if paused {
                        "Paused".to_string()
                    } else {
                        text(row, "nextLabel").to_string()
                    },
                    tone: match text(row, "lastStatus") {
                        _ if paused => "muted",
                        "failed" | "needs_attention" => "bad",
                        "no_findings" | "findings" => "good",
                        _ => "",
                    }
                    .to_string(),
                    path: String::new(),
                }
            })
            .collect(),
        empty: "No routines yet. Ask it to do something on a schedule.".to_string(),
        more: String::new(),
    }
}

fn recent_section(desk: &Value) -> DeskSection {
    DeskSection {
        id: "recent".to_string(),
        title: "Recent".to_string(),
        rows: rows(desk, "recent")
            .iter()
            .map(|row| DeskRow {
                title: match text(row, "text") {
                    "" => text(row, "title").to_string(),
                    summary => summary.to_string(),
                },
                detail: if text(row, "text").is_empty() {
                    String::new()
                } else {
                    text(row, "title").to_string()
                },
                when: text(row, "when").to_string(),
                tone: String::new(),
                path: String::new(),
            })
            .collect(),
        empty: "Nothing done yet.".to_string(),
        more: String::new(),
    }
}

fn memory_section(desk: &Value) -> DeskSection {
    let memory = &desk["memory"];
    let notes = rows(memory, "notes");
    let topics: Vec<&str> = rows(memory, "topics")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut section_rows: Vec<DeskRow> = notes
        .iter()
        .map(|row| DeskRow {
            title: text(row, "text").to_string(),
            detail: String::new(),
            when: text(row, "date").to_string(),
            tone: String::new(),
            path: String::new(),
        })
        .collect();
    if !topics.is_empty() {
        section_rows.push(DeskRow {
            title: format!("Topics: {}", topics.join(", ")),
            detail: String::new(),
            when: String::new(),
            tone: "muted".to_string(),
            path: String::new(),
        });
    }
    DeskSection {
        id: "memory".to_string(),
        title: "Memory".to_string(),
        rows: section_rows,
        empty: "It remembers nothing yet.".to_string(),
        more: more(count(memory, "count"), notes.len()),
    }
}

fn files_section(desk: &Value) -> DeskSection {
    DeskSection {
        id: "files".to_string(),
        title: "Files".to_string(),
        rows: rows(desk, "files")
            .iter()
            .map(|row| DeskRow {
                title: text(row, "name").to_string(),
                detail: String::new(),
                when: text(row, "when").to_string(),
                tone: String::new(),
                path: text(row, "path").to_string(),
            })
            .collect(),
        empty: "No files yet.".to_string(),
        more: String::new(),
    }
}

fn more(total: u64, shown: usize) -> String {
    let rest = total.saturating_sub(shown as u64);
    if rest == 0 {
        String::new()
    } else {
        format!("{rest} more")
    }
}

/// The desk of this chat's GBot, or `None` in any other chat.
pub fn build(state: &ChatState) -> Option<GbotDesk> {
    let threads = state.session.coordinator_threads.as_deref()?;
    let desk = threads.get("gbotDesk").filter(|desk| desk.is_object())?;
    if text(desk, "botId").is_empty() {
        return None;
    }
    let mut counts = Vec::new();
    if desk["askModeSafety"].as_bool() == Some(true) {
        counts.push("Ask mode · GBot safety".to_string());
    }
    let open_work = count(desk, "openWorkTotal");
    if open_work > 0 {
        counts.push(format!("{open_work} open"));
    }
    let routines = rows(desk, "routines").len() as u64;
    if routines > 0 {
        counts.push(plural(routines, "routine", "routines"));
    }
    let notes = count(&desk["memory"], "count");
    if notes > 0 {
        counts.push(plural(notes, "note", "notes"));
    }
    let next = &desk["nextRun"];
    let next_line = if text(next, "name").is_empty() || text(desk, "status") == "paused" {
        String::new()
    } else if text(next, "label").is_empty() {
        format!("Next: {}", text(next, "name"))
    } else {
        format!("Next: {} · {}", text(next, "name"), text(next, "label"))
    };
    let role = match (text(desk, "title"), text(desk, "description")) {
        ("", description) => description.to_string(),
        (title, "") => title.to_string(),
        (title, description) => format!("{}. {description}", title.trim_end_matches('.')),
    };
    Some(GbotDesk {
        bot_id: text(desk, "botId").to_string(),
        name: text(desk, "name").to_string(),
        color_hex: text(desk, "colorHex").to_string(),
        face: text(desk, "face").to_string(),
        status: text(desk, "status").to_string(),
        status_line: status_line(desk),
        next_line,
        counts,
        open: state.extras.gbot_desk_open,
        role,
        sections: vec![
            work_section(desk),
            routines_section(desk),
            recent_section(desk),
            memory_section(desk),
            files_section(desk),
        ],
        folder: text(desk, "folder").to_string(),
    })
}

/// `setGbotDeskOpen`: the strip opens the desk (`open: true`) or folds it.
pub fn set_open(state: &mut ChatState, open: bool) -> Vec<Effect> {
    state.extras.gbot_desk_open = open;
    state.core.request_publish();
    Vec::new()
}
