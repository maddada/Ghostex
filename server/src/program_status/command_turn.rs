//! Whether the turn a Claude Code program reports as ended ran a command instead of a model reply.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::domain::DomainRepository;
use crate::session_status::parse_iso_ms;

use super::DerivedProgramStatus;

/// How long to wait for the transcript to show how the turn ended; Claude writes its rows about
/// 0.1s after the report.
const WAIT_FOR_ROWS: Duration = Duration::from_millis(2_000);
const POLL: Duration = Duration::from_millis(25);
/// A command's rows are written up to a moment before Claude reports its turn over.
const ROWS_BEFORE_REPORT_MS: i64 = 5_000;
/// `/clear` is seen within this long before the report that ends its turn, or after it.
const CLEAR_BEFORE_REPORT_MS: i64 = 1_000;
const TAIL_BYTES: u64 = 256 * 1024;

#[derive(Debug, PartialEq)]
enum TurnRows {
    /// The newest turn row is a compaction or a local command's output.
    Command,
    /// The newest turn row is a model reply.
    Reply,
    /// Nothing of this turn's end is written yet.
    NotYet,
}

fn clears() -> &'static Mutex<HashMap<(String, String), i64>> {
    static CLEARS: OnceLock<Mutex<HashMap<(String, String), i64>>> = OnceLock::new();
    CLEARS.get_or_init(Default::default)
}

/// Claude said it started a cleared conversation (`SessionStart` with source `clear`).
pub(crate) fn note_claude_cleared(project_id: &str, session_id: &str) {
    if let Ok(mut clears) = clears().lock() {
        clears.insert(
            (project_id.to_string(), session_id.to_string()),
            chrono::Utc::now().timestamp_millis(),
        );
    }
}

fn cleared_since(project_id: &str, session_id: &str, since_ms: i64) -> bool {
    clears().lock().is_ok_and(|clears| {
        clears
            .get(&(project_id.to_string(), session_id.to_string()))
            .is_some_and(|at| *at >= since_ms)
    })
}

/// Waits to learn how the turn a Claude Code program just reported over ran, and returns true only
/// when it was a command or a compaction with no reply after it.
///
/// CDXC:Notifications 2026-12-05 WHY:
/// A Terminal-based Claude chat's status comes from Claude Code's own program-status reports, which end `/compact` and `/context` with `done` (or `idle`, taken as finished) exactly as they end a reply, and `/clear` too when a hook makes it work for a moment (Claude Code 2.1.335). The hooks and the transcript watcher cannot move such a session, so the report is checked here. Only a positive sign keeps the turn quiet (CDXC:Notifications 2026-12-05 DECISION in agents/command_turns.rs): the transcript's newest turn row is a command's output or a compaction, or Claude said the conversation was cleared (right after `/clear` the session still names the old transcript until the next turn). A reply, an unreadable transcript or rows that never come notify as before.
pub(super) fn ended_a_command(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    derived: &DerivedProgramStatus,
) -> bool {
    let Some(record) = derived
        .record
        .as_ref()
        .filter(|record| record.app.as_deref() == Some("claude-code"))
    else {
        return false;
    };
    let started = Instant::now();
    loop {
        if cleared_since(
            project_id,
            session_id,
            record.updated_at_ms - CLEAR_BEFORE_REPORT_MS,
        ) {
            return true;
        }
        let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
            return false;
        };
        let rows = session
            .pointer("/runtimeSettings/agentSessionPath")
            .and_then(Value::as_str)
            .map_or(TurnRows::NotYet, |path| {
                turn_rows(
                    Path::new(path),
                    record.updated_at_ms - ROWS_BEFORE_REPORT_MS,
                )
            });
        match rows {
            TurnRows::Command => return true,
            TurnRows::Reply => return false,
            TurnRows::NotYet if started.elapsed() >= WAIT_FOR_ROWS => return false,
            TurnRows::NotYet => std::thread::sleep(POLL),
        }
    }
}

/// The newest turn row of a Claude transcript written since `since_ms`.
fn turn_rows(path: &Path, since_ms: i64) -> TurnRows {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        let length = file.metadata()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let Ok(bytes) = read() else {
        return TurnRows::NotYet;
    };
    for line in String::from_utf8_lossy(&bytes).lines().rev() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if row["isSidechain"] == true {
            continue;
        }
        let Some(rows) = classify(&row) else {
            continue;
        };
        let recent = row["timestamp"]
            .as_str()
            .and_then(parse_iso_ms)
            .is_some_and(|at| at >= since_ms);
        return if recent { rows } else { TurnRows::NotYet };
    }
    TurnRows::NotYet
}

/// What one row says about the turn; `None` for rows that say nothing about it.
fn classify(row: &Value) -> Option<TurnRows> {
    if crate::acp::claude_in_place_compaction::is_compaction_row(row) {
        return None;
    }
    match row["type"].as_str()? {
        "assistant" => Some(TurnRows::Reply),
        "system" => match row["subtype"].as_str()? {
            "turn_duration" => Some(TurnRows::Reply),
            "compact_boundary" | "local_command" => Some(TurnRows::Command),
            _ => None,
        },
        "user" => {
            if row["isMeta"] == true {
                return None;
            }
            let content = &row["message"]["content"];
            let text = match content {
                Value::String(text) => text.as_str(),
                _ => content
                    .as_array()?
                    .iter()
                    .find_map(|part| part["text"].as_str())?,
            };
            // A prompt, or a command that expands to one, still waits for its reply.
            Some(if text.starts_with("<local-command-stdout>") {
                TurnRows::Command
            } else {
                TurnRows::NotYet
            })
        }
        _ => None,
    }
}
