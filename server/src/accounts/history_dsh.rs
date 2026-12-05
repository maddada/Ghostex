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

/// When an event happened: its own `time`, else its stream's last chunk (milliseconds); None
/// leaves it to the session's start.
fn time_of(event: &Value, data: &Value) -> Option<i64> {
    event["time"].as_i64().or_else(|| {
        data["stream"]
            .as_array()?
            .iter()
            .rev()
            .find_map(|item| item["time"].as_i64())
    })
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

/// A session log bigger than this, or decoding to more, is not read (and the scan says so).
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DECODED_BYTES: usize = 128 * 1024 * 1024;

/// One model call, before the session's own id and start are known.
struct Call {
    index: usize,
    key: Option<String>,
    seq: Option<i64>,
    millis: Option<i64>,
    model: String,
    parts: Parts,
}

/// Every model call in one session log. Each line is parsed on its own and only the call's
/// numbers are kept, so a long log never sits in memory as parsed events.
pub(super) fn read(path: &std::path::Path) -> io::Result<Vec<Entry>> {
    let log =
        crate::session_chat_dsh::read_dsh_log_bounded(path, MAX_FILE_BYTES, MAX_DECODED_BYTES)
            .ok_or_else(|| io::Error::other("DeepSeek Harness log unreadable or too large"))?;
    let mut session = None;
    let mut created = 0;
    // A fork's inherited events end at its last `session/end-seed` marked inherited.
    let mut start = 0;
    let mut model = String::new();
    let mut calls = Vec::new();
    for (index, line) in log.lines().enumerate() {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let data = &event["data"];
        match event["type"].as_str().unwrap_or_default() {
            "session" if session.is_none() => {
                session = text(&event["id"]).map(str::to_owned);
                created = event["createdAt"].as_i64().unwrap_or(0);
            }
            "session/end-seed" if data["inherited"] == true => start = index + 1,
            "request/context" => {
                if let Some(name) = data["model"].as_str() {
                    model = name.to_owned();
                }
            }
            "assistant/message" | "assistant/attempt" | "compaction/summary" => {
                let Some(usage) = usage_of(data) else {
                    continue;
                };
                let parts = Parts {
                    input: number(usage, "inputTokens"),
                    cache_read: number(usage, "cacheReadTokens"),
                    cache_write: number(usage, "cacheWriteTokens"),
                    output: number(usage, "outputTokens"),
                };
                if parts.input + parts.cache_read + parts.cache_write + parts.output == 0 {
                    continue;
                }
                let source = &data["message"]["source"];
                let key = match (text(&data["message"]["id"]), text(&data["compactionId"])) {
                    (Some(id), _) => Some(format!("dsh:{id}")),
                    (None, Some(id)) => Some(format!("dsh:compaction:{id}")),
                    (None, None) => None,
                };
                calls.push(Call {
                    index,
                    key,
                    seq: event["seq"].as_i64(),
                    millis: time_of(&event, data),
                    model: text(&source["replayState"]["response"]["responseModel"])
                        .or_else(|| text(&source["model"]))
                        .unwrap_or(&model)
                        .to_owned(),
                    parts,
                });
            }
            _ => {}
        }
    }
    let session = session.unwrap_or_default();
    let mut found = Vec::new();
    for call in calls.into_iter().filter(|call| call.index >= start) {
        let Some(at) = Utc
            .timestamp_millis_opt(call.millis.unwrap_or(created))
            .single()
        else {
            continue;
        };
        found.push(Entry {
            key: call.key.unwrap_or_else(|| {
                format!("dsh:{session}:{}", call.seq.unwrap_or(call.index as i64))
            }),
            day: at.with_timezone(&Local).date_naive(),
            tokens: call.parts.input
                + call.parts.cache_read
                + call.parts.cache_write
                + call.parts.output,
            sidechain: false,
            at: at.timestamp(),
            model: call.model,
            session: session.clone(),
            parts: call.parts,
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
