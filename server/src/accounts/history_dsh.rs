//! DeepSeek Harness's token counts for the Usage window (usage_summary.rs): read from the session
//! logs it keeps on the computer, never from DeepSeek.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! DeepSeek Harness keeps `$DSH_HOME` (else `~/.dsh`, Windows too)
//! `/sessions/<project>/<session>/session[.vN].jsonl[.zstd]`, the newest generation being the one
//! it writes (session_chat_dsh.rs reads them for chat and decodes the Zstandard frames). Every model
//! call is an `assistant/message` event whose `data.usage` has `inputTokens` (uncached),
//! `cacheReadTokens`, `cacheWriteTokens` and `outputTokens` (reasoning included), with the model in
//! `data.message.source` and a random `data.message.id`; a failed or retried call is an
//! `assistant/attempt` (its usage in the last `usage` chunk of its stream) and a compaction's
//! summary a `compaction/summary`. The repo's v4 fixture confirms the message shape; attempts,
//! summaries, the envelope's `time` and fork markers come from DeepSeek Harness's source,
//! UNVERIFIED against a real log. A fork copies its parent's events with their ids, so records are
//! keyed by message id and counted once; the events up to the last inherited `session/end-seed`
//! are skipped as well. Subagents keep their own logs, read like any other. DeepSeek Harness
//! records no cost.
//! SEE-ALSO: session_chat_dsh.rs (`dsh_home`, `dsh_session_log`, `read_dsh_log`).

use std::{collections::BTreeMap, fs, io, path::PathBuf};

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

/// The usage of a call: `data.usage`, else the last `usage` chunk of its stream.
fn usage_of(data: &Value) -> Option<&Value> {
    if data["usage"].is_object() {
        return Some(&data["usage"]);
    }
    data["stream"]
        .as_array()?
        .iter()
        .rev()
        .map(|item| &item["chunk"])
        .find(|chunk| chunk["type"] == "usage" && chunk["usage"].is_object())
        .map(|chunk| &chunk["usage"])
}

/// When an event happened: its own `time`, else its stream's last chunk, else the session's start
/// (all in milliseconds).
fn time_of(event: &Value, data: &Value, created: i64) -> Option<DateTime<Utc>> {
    let millis = event["time"]
        .as_i64()
        .or_else(|| {
            data["stream"]
                .as_array()?
                .iter()
                .rev()
                .find_map(|item| item["time"].as_i64())
        })
        .unwrap_or(created);
    Utc.timestamp_millis_opt(millis).single()
}

/// Every model call in one session log.
pub(super) fn read(path: &std::path::Path) -> io::Result<Vec<Entry>> {
    let log = crate::session_chat_dsh::read_dsh_log(path)
        .ok_or_else(|| io::Error::other("DeepSeek Harness log unreadable"))?;
    let events: Vec<Value> = log
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let header = events.iter().find(|event| event["type"] == "session");
    let session = header
        .and_then(|header| header["id"].as_str())
        .map(str::to_owned)
        .unwrap_or_default();
    let created = header
        .and_then(|header| header["createdAt"].as_i64())
        .unwrap_or(0);
    // A fork's inherited events end at its last `session/end-seed` marked inherited.
    let start = events
        .iter()
        .rposition(|event| {
            event["type"] == "session/end-seed" && event["data"]["inherited"] == true
        })
        .map_or(0, |at| at + 1);
    let mut model = String::new();
    let mut found = Vec::new();
    for (index, event) in events.iter().enumerate() {
        let data = &event["data"];
        let kind = event["type"].as_str().unwrap_or_default();
        if kind == "request/context" {
            if let Some(name) = data["model"].as_str() {
                model = name.to_owned();
            }
            continue;
        }
        if index < start
            || !matches!(
                kind,
                "assistant/message" | "assistant/attempt" | "compaction/summary"
            )
        {
            continue;
        }
        let Some(usage) = usage_of(data) else {
            continue;
        };
        let parts = Parts {
            input: number(usage, "inputTokens"),
            cache_read: number(usage, "cacheReadTokens"),
            cache_write: number(usage, "cacheWriteTokens"),
            output: number(usage, "outputTokens"),
        };
        let tokens = parts.input + parts.cache_read + parts.cache_write + parts.output;
        if tokens == 0 {
            continue;
        }
        let Some(at) = time_of(event, data, created) else {
            continue;
        };
        let source = &data["message"]["source"];
        let answered_by = source["replayState"]["response"]["responseModel"]
            .as_str()
            .or_else(|| source["model"].as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(&model)
            .to_owned();
        let key = match (
            data["message"]["id"].as_str(),
            data["compactionId"].as_str(),
        ) {
            (Some(id), _) => format!("dsh:{id}"),
            (None, Some(id)) => format!("dsh:compaction:{id}"),
            (None, None) => format!(
                "dsh:{session}:{}",
                event["seq"].as_i64().unwrap_or(index as i64)
            ),
        };
        found.push(Entry {
            key,
            day: at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at.timestamp(),
            model: answered_by,
            session: session.clone(),
            parts,
            own_cost: None,
        });
    }
    Ok(found)
}

/// Each session's newest log `scope` counts that was written to on or after `first`.
pub(super) fn session_logs(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let root = crate::session_chat_dsh::dsh_home().join("sessions");
    let mut files = BTreeMap::new();
    let mut partial = false;
    let projects = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) => return (files, error.kind() != io::ErrorKind::NotFound),
    };
    for project in projects.flatten() {
        let Ok(sessions) = fs::read_dir(project.path()) else {
            partial = true;
            continue;
        };
        for session in sessions.flatten() {
            let name = session.file_name();
            if !scope.is_all() && !name.to_str().is_some_and(|id| scope.allows(id)) {
                continue;
            }
            let Some(log) = crate::session_chat_dsh::dsh_session_log(&session.path()) else {
                continue;
            };
            let Ok(metadata) = fs::metadata(&log) else {
                partial = true;
                continue;
            };
            if metadata
                .modified()
                .ok()
                .is_some_and(|t| DateTime::<Local>::from(t).date_naive() < first)
            {
                continue;
            }
            files.insert(log, metadata);
        }
    }
    (files, partial)
}
