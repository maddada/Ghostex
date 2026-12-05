//! Command Code's token counts for the Usage window (usage_summary.rs): read from the conversation
//! logs it keeps on the computer, never from its servers.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! UNVERIFIED (no Command Code log on the computer this was written on; from the 1.95.0 package).
//! Command Code keeps `<home>/.commandcode/projects/<key>/<conversation>.jsonl` (beside
//! `.checkpoints.jsonl`, `.prompts.jsonl` and other side files, not read) in Pi's tree format:
//! a `session` line, then entries with `id` and `parentId`. An answer is an assistant `message`
//! entry with `usage` (`inputTokens` includes the cache reads and writes, `cacheReadTokens`,
//! `cacheWriteTokens`, `outputTokens`, and `costUsd`, Command Code's own estimate, missing for a
//! model it has no price for) and `model`. Answers the user rewound stay in the file off the
//! active branch, which runs back from the file's last entry; like Command Code's own `/stats`,
//! only that branch counts, so the file is read whole whenever it changes. A fork copies entries
//! with their `meta.messageId`, which keys a record so it counts once.
//! SEE-ALSO: session_chat_commandcode.rs (the same folders), session_chat_decode_commandcode.rs.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde_json::Value;

use ghostex_find::scan::SessionScope;

use super::history_parser::{Entry, Parts};

/// A conversation log bigger than this is not read.
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

/// The ids on the branch that ends at the file's last entry, or None when a parent is missing
/// (a line that did not parse), in which case nothing is left out.
fn active_branch(records: &[Value]) -> Option<HashSet<String>> {
    let parents: HashMap<&str, Option<&str>> = records
        .iter()
        .filter_map(|record| Some((text(&record["id"])?, text(&record["parentId"]))))
        .collect();
    let mut current = records.iter().rev().find_map(|record| text(&record["id"]));
    let mut branch = HashSet::new();
    while let Some(id) = current {
        if !branch.insert(id.to_owned()) {
            break;
        }
        current = match parents.get(id) {
            Some(parent) => *parent,
            None => return None,
        };
    }
    Some(branch)
}

/// Every answer on the conversation's active branch.
pub(super) fn read(path: &Path) -> io::Result<Vec<Entry>> {
    if fs::metadata(path)?.len() > MAX_FILE_BYTES {
        return Err(io::Error::other("Command Code log too large"));
    }
    let bytes = fs::read(path)?;
    // A last line without its newline may still be being written; it is read next time.
    let complete = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(&bytes[..0], |end| &bytes[..=end]);
    let records: Vec<Value> = complete
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect();
    let session = records
        .iter()
        .find(|record| record["type"] == "session")
        .and_then(|record| text(&record["id"]))
        .map(str::to_owned)
        .or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let entries: Vec<&Value> = records
        .iter()
        .filter(|record| record["type"] != "session")
        .collect();
    let branch = active_branch(&records);
    let mut model = String::new();
    let mut found = Vec::new();
    for record in entries {
        if record["type"] == "model_change" {
            if let Some(changed) = text(&record["model"]) {
                model = changed.to_owned();
            }
            continue;
        }
        if record["type"] != "message" {
            continue;
        }
        let message = &record["message"];
        let usage = if record["usage"].is_object() {
            &record["usage"]
        } else {
            &message["usage"]
        };
        if !usage.is_object()
            || message["role"]
                .as_str()
                .is_some_and(|role| role != "assistant")
        {
            continue;
        }
        let id = text(&record["id"]).unwrap_or_default();
        if branch.as_ref().is_some_and(|branch| !branch.contains(id)) {
            continue;
        }
        let cache_read = number(usage, "cacheReadTokens");
        let cache_write = number(usage, "cacheWriteTokens");
        let parts = Parts {
            input: number(usage, "inputTokens")
                .saturating_sub(cache_read)
                .saturating_sub(cache_write),
            cache_read,
            cache_write,
            output: number(usage, "outputTokens"),
        };
        let tokens = parts.input + parts.cache_read + parts.cache_write + parts.output;
        if tokens == 0 {
            continue;
        }
        let Some(at) = text(&record["timestamp"])
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc))
        else {
            continue;
        };
        let message_id =
            text(&message["meta"]["messageId"]).or_else(|| text(&record["meta"]["messageId"]));
        let key = match message_id {
            Some(message_id) => format!("commandcode:{message_id}"),
            None => format!("commandcode:{session}:{id}:{}", at.timestamp_millis()),
        };
        let answered_by = text(&record["model"])
            .or_else(|| text(&message["model"]))
            .unwrap_or(&model)
            .to_owned();
        found.push(Entry {
            key,
            day: at.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: at.timestamp(),
            model: answered_by,
            session: session.clone(),
            parts,
            own_cost: usage["costUsd"].as_f64(),
        });
    }
    Ok(found)
}

/// Every conversation log `scope` counts that was written to on or after `first`; side files
/// (`<id>.checkpoints.jsonl` and the like) are left out.
pub(super) fn log_files(
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let root = crate::resume_lookup::home_dir()
        .join(".commandcode")
        .join("projects");
    let (mut files, partial) = super::history::jsonl_files(vec![root], false, scope, first);
    files.retain(|path, _| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| !stem.contains('.'))
    });
    (files, partial)
}
